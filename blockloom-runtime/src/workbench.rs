//! Optional in-game Workbench runtime host, per-seat input fence, cosmetic
//! adapters and lightweight Create shelf.
//!
//! When the project sets `WorkbenchMode::Off` (the default) or when the player
//! binary is built without the `workbench` feature, no Create shelf, shortcut,
//! registration or write endpoint is active.

use bevy::prelude::*;
use blockloom_protocol::{EncounterTraceEntry, WorkbenchRuntimeStatus};

/// Latest authoritative traces mirrored onto the drawing world for status reports.
#[derive(Resource, Default, Clone)]
pub struct ClientWorkbenchMirror {
    pub encounter_trace: Vec<EncounterTraceEntry>,
    pub workbench: Option<WorkbenchRuntimeStatus>,
}

/// Marker on the standalone Bevy UI shelf root (distinct from `UiManager` and
/// independent of `WorldCamera`).
#[cfg(feature = "workbench")]
#[derive(Component)]
pub struct WorkbenchShelfRoot;

#[cfg(feature = "workbench")]
#[derive(Component)]
pub struct WorkbenchShelfText;

#[cfg(feature = "workbench")]
mod enabled {
    use super::*;
    use crate::engine::{ActorId, Engine};
    use crate::server::SeatView;
    use crate::simulation::SimStep;
    use bevy::input::gamepad::{Gamepad, GamepadButton};
    use bevy::input::touch::Touches;
    use blockloom_core::project::Project;
    use blockloom_core::scene::Visual;
    use blockloom_core::vm::Effect;
    use blockloom_core::workbench::{
        BrushOp, BrushOwner, CellState, CommitOutcome, ControlPhase, GraphSessionHost, OwnerBroker,
        ReadinessReceipt, SeatFocus, SeatInputRouter, SeatMode, SeatPolicy, TargetDomain,
        TargetKey, VariationStore, WorkbenchIdentity, WorkbenchMode, WorkbenchPolicy,
        WorkbenchSettings,
    };
    use blockloom_protocol::{EditorMessage, RuntimeMessage, WorkbenchCommand, WorkbenchEvent};
    use std::collections::{BTreeSet, HashMap, HashSet};
    use std::sync::Arc;

    #[derive(Debug, Clone)]
    enum StrokeKind {
        Owner,
        Voxel {
            plugin: String,
            /// Each entry holds `(cell, previous_json_color_or_null, written_version)`.
            edits: Vec<([i32; 3], serde_json::Value, u64)>,
        },
    }

    fn is_valid_hex_color(raw: &str) -> bool {
        let Some(hex) = raw.strip_prefix('#') else {
            return false;
        };
        matches!(hex.len(), 3 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    }

    /// Runtime Workbench state for the local seat. Stored as its own Bevy
    /// resource so `Level` rebuilds never erase staged overlays or undo history.
    #[derive(Resource)]
    pub struct WorkbenchHost {
        pub settings: WorkbenchSettings,
        pub router: SeatInputRouter,
        pub owner: BrushOwner,
        pub broker: OwnerBroker,
        #[allow(dead_code)]
        pub graph_host: Option<GraphSessionHost>,
        #[allow(dead_code)]
        pub variations: VariationStore,
        /// Keyboard/device epoch used by the local seat router.
        kb_epoch: u64,
        /// Controls held at the moment of a Play <-> Create transition; both
        /// charged-release edges (on entry) and false press edges (on exit)
        /// stay suppressed until neutral is observed.
        pub fenced_keys: HashSet<String>,
        pub fenced_mouse: HashSet<String>,
        pub fenced_pad0: HashSet<String>,
        pub fenced_touches: HashSet<u64>,
        pub fenced_actions: HashSet<String>,
        /// Last raw device holds observed before fencing, so programmatic
        /// `SetMode` exits fence controls held during Create as well.
        last_raw_keys: HashSet<String>,
        last_raw_mouse: HashSet<String>,
        last_raw_pad0: HashSet<String>,
        last_raw_touches: HashSet<u64>,
        /// Frozen SeatView while in Create mode so moving the Create camera
        /// never turns the live pawn.
        pub frozen_seat_view: Option<SeatView>,
        /// True when a neutral sensor snapshot must be pushed to the server.
        pub needs_neutral_server_sync: bool,
        /// True when the server must also reset Player 0's motor input boundary.
        pub needs_motor_reset_sync: bool,
        /// True for the rest of the frame when Escape exited Create mode.
        pub consumed_escape_this_frame: bool,
        /// Pending visual effects emitted by cosmetic prop paints and undos.
        pub pending_effects: Vec<Effect>,
        /// Ordered undo stack across tile/prop (`BrushOwner`) and voxel strokes.
        stroke_stack: Vec<StrokeKind>,
        pub last_notice: String,
        next_cmd_id: u64,
    }

    impl Default for WorkbenchHost {
        fn default() -> Self {
            let mut router = SeatInputRouter::new(SeatPolicy::Release, false, false);
            let kb_epoch = router.connect_device("kb", &[]);
            let identity = WorkbenchIdentity {
                pack_id: String::new(),
                world_epoch: 1,
                domain: TargetDomain::Tile,
                adapter_id: "tile:paint/v1".into(),
            };
            Self {
                settings: WorkbenchSettings::default(),
                router,
                owner: BrushOwner::new(identity, false),
                broker: OwnerBroker::default(),
                graph_host: None,
                variations: VariationStore::default(),
                kb_epoch,
                fenced_keys: HashSet::new(),
                fenced_mouse: HashSet::new(),
                fenced_pad0: HashSet::new(),
                fenced_touches: HashSet::new(),
                fenced_actions: HashSet::new(),
                last_raw_keys: HashSet::new(),
                last_raw_mouse: HashSet::new(),
                last_raw_pad0: HashSet::new(),
                last_raw_touches: HashSet::new(),
                frozen_seat_view: None,
                needs_neutral_server_sync: false,
                needs_motor_reset_sync: false,
                consumed_escape_this_frame: false,
                pending_effects: Vec::new(),
                stroke_stack: Vec::new(),
                last_notice: String::new(),
                next_cmd_id: 0,
            }
        }
    }

    impl WorkbenchHost {
        /// Re-seeds Workbench policy and adapters from `project`. Sealed
        /// (`WorkbenchMode::Off`) projects stay completely inert.
        pub fn sync_from_project(&mut self, project: &Project, world_epoch: u64) {
            self.settings = project.workbench.clone();
            let enabled = self.settings.is_enabled();
            let policy = if enabled {
                SeatPolicy::Creative
            } else {
                SeatPolicy::Release
            };
            self.router = SeatInputRouter::new(policy, enabled, self.settings.strict_input_fence);
            self.kb_epoch = self.router.connect_device("kb", &[]);
            self.fenced_keys.clear();
            self.fenced_mouse.clear();
            self.fenced_pad0.clear();
            self.fenced_touches.clear();
            self.fenced_actions.clear();
            self.last_raw_keys.clear();
            self.last_raw_mouse.clear();
            self.last_raw_pad0.clear();
            self.last_raw_touches.clear();
            self.frozen_seat_view = None;
            self.needs_neutral_server_sync = false;
            self.needs_motor_reset_sync = false;
            self.consumed_escape_this_frame = false;
            self.pending_effects.clear();
            self.stroke_stack.clear();
            self.last_notice.clear();

            let domain = if project.active_scene().world.mode.is_3d() {
                TargetDomain::Voxel
            } else {
                TargetDomain::Tile
            };
            let adapter_id = match domain {
                TargetDomain::Voxel => "voxel:paint/v1",
                TargetDomain::Tile => "tile:paint/v1",
                TargetDomain::Prop => "prop:paint/v1",
            };
            let identity = WorkbenchIdentity {
                pack_id: project.id.clone(),
                world_epoch,
                domain,
                adapter_id: adapter_id.to_string(),
            };
            let mut owner = BrushOwner::new(identity, enabled);
            owner.max_nodes = self.settings.max_graph_nodes;
            owner.max_visits = self.settings.max_visits_per_stroke;
            owner.max_writes = self.settings.max_writes_per_stroke;
            for mat in &self.settings.approved_materials {
                owner.approved_materials.insert(mat.clone());
            }
            for tile in &self.settings.approved_tiles {
                owner.approved_materials.insert(format!("tile:{tile}"));
            }
            self.owner = owner;
            self.broker = OwnerBroker::default();
            self.graph_host = None;
        }

        pub fn is_fenced(&self) -> bool {
            self.router.exposed() && self.router.blocks_gameplay()
        }

        pub fn is_exposed(&self) -> bool {
            self.router.exposed()
        }

        pub fn is_key_fenced(&self, key: &str) -> bool {
            self.fenced_keys.contains(key)
        }

        pub fn is_mouse_fenced(&self, button: &str) -> bool {
            self.fenced_mouse.contains(button)
        }

        pub fn is_pad0_fenced(&self, button: &str) -> bool {
            self.fenced_pad0.contains(button)
        }

        pub fn is_touch_fenced(&self, id: u64) -> bool {
            self.fenced_touches.contains(&id)
        }

        /// Records raw live device holds before fencing and clears any fence
        /// entry whose control has returned to neutral while in Play mode.
        pub fn record_raw_inputs(
            &mut self,
            keys: &HashSet<String>,
            mouse: &HashSet<String>,
            pad0: &HashSet<String>,
            touches: &HashSet<u64>,
        ) {
            self.last_raw_keys = keys.clone();
            self.last_raw_mouse = mouse.clone();
            self.last_raw_pad0 = pad0.clone();
            self.last_raw_touches = touches.clone();
            if !self.is_fenced() {
                self.release_neutral_keys(keys);
                self.fenced_mouse.retain(|b| mouse.contains(b));
                self.fenced_pad0.retain(|b| pad0.contains(b));
                self.fenced_touches.retain(|id| touches.contains(id));
            }
        }

        pub fn fence_action(&mut self, action_lower: &str) {
            self.fenced_actions.insert(action_lower.to_string());
        }

        /// Returns true if `action_lower` is still suppressed after a Play <-> Create
        /// transition, clearing the fence once neutral (`!raw_held`) is observed.
        pub fn check_action_fenced(&mut self, action_lower: &str, raw_held: bool) -> bool {
            if self.fenced_actions.contains(action_lower) {
                if !raw_held {
                    self.fenced_actions.remove(action_lower);
                }
                true
            } else {
                false
            }
        }

        pub fn take_neutral_server_sync(&mut self) -> bool {
            std::mem::take(&mut self.needs_neutral_server_sync)
        }

        pub fn take_motor_reset_sync(&mut self) -> bool {
            std::mem::take(&mut self.needs_motor_reset_sync)
        }

        pub fn consumed_escape(&self) -> bool {
            self.consumed_escape_this_frame
        }

        pub fn live_mode_overlay(&self) -> Option<(String, String, Option<String>)> {
            if !self.router.exposed() {
                return None;
            }
            Some((
                match self.router.mode {
                    SeatMode::Play => "play",
                    SeatMode::Create => "create",
                }
                .to_string(),
                match self.router.focus {
                    SeatFocus::Play => "play",
                    SeatFocus::Tools => "tools",
                    SeatFocus::Text => "text",
                    SeatFocus::Viewport => "viewport",
                    SeatFocus::Suspended => "suspended",
                }
                .to_string(),
                self.router.region.clone(),
            ))
        }

        /// Freezes the seat's camera view while in Create mode so moving a Create
        /// camera never turns the live pawn.
        pub fn frozen_or_live_view(&mut self, live: SeatView) -> SeatView {
            if self.is_fenced() {
                self.frozen_seat_view.get_or_insert(live).clone()
            } else {
                self.frozen_seat_view = None;
                live
            }
        }

        pub fn status(&self, save_branch: Option<&str>) -> Option<WorkbenchRuntimeStatus> {
            if !self.settings.is_enabled() {
                return None;
            }
            Some(WorkbenchRuntimeStatus {
                enabled: self.router.exposed(),
                mode: match self.router.mode {
                    SeatMode::Play => "play",
                    SeatMode::Create => "create",
                }
                .to_string(),
                focus: match self.router.focus {
                    SeatFocus::Play => "play",
                    SeatFocus::Tools => "tools",
                    SeatFocus::Text => "text",
                    SeatFocus::Viewport => "viewport",
                    SeatFocus::Suspended => "suspended",
                }
                .to_string(),
                region: self.router.region.clone(),
                save_branch: save_branch.map(str::to_string),
                undo_depth: self.stroke_stack.len(),
                revision: self.owner.revision,
            })
        }

        fn fence_held_devices(
            &mut self,
            held_keys: &HashSet<String>,
            mouse: &HashSet<String>,
            pad0: &HashSet<String>,
            touches: &HashSet<u64>,
        ) {
            self.fenced_keys.extend(held_keys.iter().cloned());
            self.fenced_keys.extend(self.last_raw_keys.iter().cloned());
            self.fenced_keys.insert("f6".to_string());
            self.fenced_keys.insert("escape".to_string());
            self.fenced_mouse.extend(mouse.iter().cloned());
            self.fenced_mouse
                .extend(self.last_raw_mouse.iter().cloned());
            self.fenced_pad0.extend(pad0.iter().cloned());
            self.fenced_pad0.extend(self.last_raw_pad0.iter().cloned());
            self.fenced_touches.extend(touches.iter().copied());
            self.fenced_touches
                .extend(self.last_raw_touches.iter().copied());
        }

        /// Enters Create mode for the local seat, neutralizing Player-0 motors
        /// without synthesizing a jump-cut release and fencing currently held
        /// keys, mouse, pad 0, touches and actions until neutral is observed.
        pub fn enter_create(
            &mut self,
            region: &str,
            held_keys: &HashSet<String>,
            prev_actions: &HashMap<String, bool>,
        ) -> bool {
            if !self.router.enter_create(region) {
                return false;
            }
            self.fence_held_devices(held_keys, &HashSet::new(), &HashSet::new(), &HashSet::new());
            for (name, &held) in prev_actions {
                if held {
                    self.fenced_actions.insert(name.clone());
                }
            }
            reset_seat0_motors();
            self.needs_neutral_server_sync = true;
            self.needs_motor_reset_sync = true;
            self.last_notice = format!("Create active ({region})");
            true
        }

        /// Leaves Create mode, keeping currently held keys, mouse, pad 0 and
        /// touches fenced until neutral so exiting never triggers a false press.
        pub fn leave_create(&mut self, held_keys: &HashSet<String>) {
            self.router.leave_create();
            self.fence_held_devices(held_keys, &HashSet::new(), &HashSet::new(), &HashSet::new());
            self.frozen_seat_view = None;
            reset_seat0_motors();
            self.needs_motor_reset_sync = true;
            self.last_notice = "Returned to Play".to_string();
        }

        /// Exits Create mode and clears active input fences when playback stops.
        pub fn reset_on_stop(&mut self) {
            self.router.leave_create();
            self.fenced_keys.clear();
            self.fenced_mouse.clear();
            self.fenced_pad0.clear();
            self.fenced_touches.clear();
            self.fenced_actions.clear();
            self.frozen_seat_view = None;
            self.consumed_escape_this_frame = false;
            self.pending_effects.clear();
        }

        /// Re-syncs the keyboard fence with live held keys and unblocks keys
        /// that have returned to neutral.
        pub fn release_neutral_keys(&mut self, live_keys: &HashSet<String>) {
            let cookie = self.router.cookie();
            let released: Vec<String> = self
                .fenced_keys
                .iter()
                .filter(|k| !live_keys.contains(*k))
                .cloned()
                .collect();
            for key in released {
                self.fenced_keys.remove(&key);
                let _ = self.router.route_input(
                    "kb",
                    self.kb_epoch,
                    &key,
                    ControlPhase::Neutral,
                    self.router.focus,
                    &cookie,
                );
            }
        }

        /// Refreshes a cached tile cell against the live map, bumping its
        /// version if gameplay modified the cell since the last cosmetic stroke.
        fn sync_tile_cell_from_live(&mut self, key: &TargetKey, live_tile: i32) {
            let live_val = format!("tile:{live_tile}");
            match self.owner.cells.get_mut(key) {
                Some(cell) => {
                    if cell.value != live_val {
                        cell.value = live_val;
                        cell.version += 1;
                    }
                }
                None => {
                    self.owner.cells.insert(
                        key.clone(),
                        CellState {
                            value: live_val,
                            version: 1,
                            solid: true,
                        },
                    );
                }
            }
        }

        /// Cosmetic 2D tile paint through the owner broker and `Level::touch_visual`
        /// (redraws tile mesh without touching physics colliders or query revisions).
        pub fn paint_tile(
            &mut self,
            level: &mut crate::tiles::Level,
            actor: &str,
            x: i32,
            y: i32,
            tile: i32,
        ) -> Result<u64, String> {
            if !self.settings.is_enabled() {
                return Err(
                    "Workbench is disabled on this project: enable it in Project Settings".into(),
                );
            }
            let mat = format!("tile:{tile}");
            if !self.settings.approved_tiles.is_empty()
                && !self.owner.approved_materials.contains(&mat)
            {
                return Err(format!(
                    "Tile {tile} is not in approved_tiles: add it in Workbench settings"
                ));
            }
            if self.settings.approved_tiles.is_empty() {
                self.owner.approved_materials.insert(mat.clone());
            }
            let Some(map_arc) = level.maps.get(actor) else {
                return Err(format!(
                    "No tilemap on actor \"{actor}\": choose an actor with a Tilemap look"
                ));
            };
            if x < 0 || y < 0 || x as u32 >= map_arc.width || y as u32 >= map_arc.height {
                return Err(format!(
                    "Tile ({x}, {y}) is outside tilemap bounds: pick a cell on the map"
                ));
            }
            let sheet_cells = (map_arc.sheet_columns.max(1) * map_arc.sheet_rows.max(1)) as i32;
            if tile < -1 || tile >= sheet_cells {
                return Err(format!(
                    "Tile index {tile} is outside the tileset sheet: pick a tile between -1 and {}",
                    sheet_cells - 1
                ));
            }
            let current = map_arc.tile_at(x as u32, y as u32).unwrap_or(-1);
            let is_solid = |t: i32| map_arc.solid && t >= 0 && !map_arc.passable.contains(&t);
            let current_solid = is_solid(current);
            let next_solid = is_solid(tile);
            if current_solid != next_solid {
                return Err(
                    "Cosmetic tile paint cannot change solidity: paint solid cells with another solid tile and passable cells with another passable tile"
                        .into(),
                );
            }
            let key = TargetKey::TileCell {
                actor: actor.to_string(),
                x,
                y,
            };
            self.owner.allowed_scope.insert(key.clone());
            self.sync_tile_cell_from_live(&key, current);
            self.next_cmd_id += 1;
            let cmd_id = format!("tile-paint-{}", self.next_cmd_id);
            let ops = [BrushOp::TileCell {
                actor: actor.to_string(),
                x,
                y,
                mask_existing: None,
                value: mat,
            }];
            let token = self
                .broker
                .issue(&self.owner, "owner", cmd_id, &ops, &BTreeSet::new(), 4)
                .map_err(|outcome| {
                    format!("Brush plan rejected ({outcome:?}): check scope and palette")
                })?;
            let next_rev = self.owner.revision + 1;
            // Cosmetic tile paint preserves the existing collider generation.
            let outcome = self.broker.confirm(
                &mut self.owner,
                "owner",
                &token,
                ReadinessReceipt {
                    visuals_rev: next_rev,
                    collision_rev: next_rev,
                },
            );
            match outcome {
                CommitOutcome::Applied { revision } => {
                    if let Some(map) = level.maps.get_mut(actor) {
                        let live = Arc::make_mut(map);
                        live.set_tile(x as u32, y as u32, tile);
                        level.touch_visual(actor);
                    }
                    self.stroke_stack.push(StrokeKind::Owner);
                    self.last_notice = format!("Painted tile ({x}, {y}) [rev {revision}]");
                    Ok(revision)
                }
                CommitOutcome::NoOp => {
                    self.last_notice = "Unchanged".to_string();
                    Ok(self.owner.revision)
                }
                other => Err(format!(
                    "Brush commit declined ({other:?}): re-preview and retry"
                )),
            }
        }

        /// Cosmetic prop color override through the owner broker (emits a real
        /// `Effect::SetColor` without mutating colliders or authored assets).
        pub fn paint_prop(
            &mut self,
            engine: &Engine,
            actor: &str,
            color: &str,
        ) -> Result<u64, String> {
            if !self.settings.is_enabled() {
                return Err(
                    "Workbench is disabled on this project: enable it in Project Settings".into(),
                );
            }
            if !is_valid_hex_color(color) {
                return Err(format!(
                    "Invalid prop color \"{color}\": use a hex color like #RRGGBB"
                ));
            }
            if !self.settings.approved_materials.is_empty()
                && !self.owner.approved_materials.contains(color)
            {
                return Err(format!(
                    "Color \"{color}\" is not in approved_materials: choose an approved material"
                ));
            }
            if self.settings.approved_materials.is_empty() {
                self.owner.approved_materials.insert(color.to_string());
            }
            let Some(doc_actor) = engine.actor(actor) else {
                return Err(format!(
                    "Unknown actor \"{actor}\": choose an active prop actor"
                ));
            };
            let current = match doc_actor.visual() {
                Some(Visual::Rect { color, .. })
                | Some(Visual::Circle { color, .. })
                | Some(Visual::Cuboid { color, .. })
                | Some(Visual::Sphere { color, .. }) => color.clone(),
                _ => "#FFFFFF".to_string(),
            };
            let key = TargetKey::PropSlot {
                actor: actor.to_string(),
                slot: "tint".to_string(),
            };
            self.owner.allowed_scope.insert(key.clone());
            self.owner.cells.entry(key).or_insert_with(|| CellState {
                value: current,
                version: 1,
                solid: true,
            });
            self.next_cmd_id += 1;
            let cmd_id = format!("prop-paint-{}", self.next_cmd_id);
            let ops = [BrushOp::PropSlot {
                actor: actor.to_string(),
                slot: "tint".to_string(),
                value: color.to_string(),
            }];
            let token = self
                .broker
                .issue(&self.owner, "owner", cmd_id, &ops, &BTreeSet::new(), 4)
                .map_err(|o| format!("Prop paint plan rejected ({o:?}): check approved palette"))?;
            let next_rev = self.owner.revision + 1;
            match self.broker.confirm(
                &mut self.owner,
                "owner",
                &token,
                ReadinessReceipt {
                    visuals_rev: next_rev,
                    collision_rev: next_rev,
                },
            ) {
                CommitOutcome::Applied { revision } => {
                    self.pending_effects.push(Effect::SetColor {
                        actor: actor.to_string(),
                        color: color.to_string(),
                    });
                    self.stroke_stack.push(StrokeKind::Owner);
                    self.last_notice = format!("Painted prop {actor} [rev {revision}]");
                    Ok(revision)
                }
                CommitOutcome::NoOp => {
                    self.last_notice = "Unchanged".to_string();
                    Ok(self.owner.revision)
                }
                other => Err(format!("Prop paint declined ({other:?}): retry the stroke")),
            }
        }

        /// Cosmetic VOXEL paint stroke routed through the hosted VOXEL plugin's
        /// `paint_commit` op under the active Workbench mode and write budget.
        pub fn paint_voxel(
            &mut self,
            engine: &mut Engine,
            plugin: &str,
            color: &str,
            edits: &[([i32; 3], u64)],
        ) -> Result<u64, String> {
            if !self.settings.is_enabled() {
                return Err(
                    "Workbench is disabled on this project: enable it in Project Settings".into(),
                );
            }
            if !self.settings.approved_materials.is_empty()
                && !self.owner.approved_materials.contains(color)
            {
                return Err(format!(
                    "Color \"{color}\" is not in approved_materials: choose an approved material"
                ));
            }
            if edits.is_empty() {
                return Err(
                    "Voxel paint stroke has no cells: select at least one surface cell".into(),
                );
            }
            if edits.len() > self.settings.max_writes_per_stroke {
                return Err(format!(
                    "Voxel paint stroke exceeds max_writes_per_stroke ({}): shrink the brush",
                    self.settings.max_writes_per_stroke
                ));
            }
            let payload = serde_json::json!({
                "color": color,
                "edits": edits
                    .iter()
                    .map(|(cell, ver)| serde_json::json!({
                        "cell": cell,
                        "expected_version": ver,
                    }))
                    .collect::<Vec<_>>(),
            });
            let reply =
                crate::plugins::call_workbench_op(engine, plugin, "paint_commit", &payload)?;
            let mut undo_edits = Vec::new();
            if let Some(applied) = reply.get("applied").and_then(|v| v.as_array()) {
                for row in applied {
                    let Some(cell_arr) = row.get("cell").and_then(|v| v.as_array()) else {
                        continue;
                    };
                    if cell_arr.len() != 3 {
                        continue;
                    }
                    let (Some(x), Some(y), Some(z)) = (
                        cell_arr[0].as_i64(),
                        cell_arr[1].as_i64(),
                        cell_arr[2].as_i64(),
                    ) else {
                        continue;
                    };
                    // Preserve raw JSON value (`[r, g, b]` array or `null`) so
                    // `paint_undo` restores the prior tint color verbatim.
                    let prev = row
                        .get("previous")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    let ver = row.get("version").and_then(|v| v.as_u64()).unwrap_or(0);
                    undo_edits.push(([x as i32, y as i32, z as i32], prev, ver));
                }
            }
            if undo_edits.is_empty() {
                self.last_notice = "Unchanged".to_string();
                return Ok(self.owner.revision);
            }
            self.owner.revision += 1;
            let rev = self.owner.revision;
            self.stroke_stack.push(StrokeKind::Voxel {
                plugin: plugin.to_string(),
                edits: undo_edits,
            });
            self.last_notice = format!("Painted {} voxel cell(s) [rev {rev}]", edits.len());
            Ok(rev)
        }

        /// Version-monotonic undo for the top `BrushOwner` (tile or prop) stroke.
        pub fn undo_top(&mut self, level: &mut crate::tiles::Level) -> Result<u64, String> {
            if !self.settings.is_enabled() {
                return Err(
                    "Workbench is disabled on this project: enable it in Project Settings".into(),
                );
            }
            let Some(top_id) = self.owner.history.last().cloned() else {
                return Err("Nothing to undo: apply a cosmetic stroke first".into());
            };
            let prev = self
                .owner
                .journal
                .get(&top_id)
                .map(|r| r.previous.clone())
                .unwrap_or_default();
            // Refresh every touched tile cell against the live map so any
            // gameplay edit since the brush stroke triggers a version conflict
            // instead of being overwritten by undo.
            for key in prev.keys() {
                if let TargetKey::TileCell { actor, x, y } = key
                    && let Some(map_arc) = level.maps.get(actor)
                    && *x >= 0
                    && *y >= 0
                    && let Some(live_tile) = map_arc.tile_at(*x as u32, *y as u32)
                {
                    self.sync_tile_cell_from_live(key, live_tile);
                }
            }
            let next_rev = self.owner.revision + 1;
            match self.owner.undo(
                &top_id,
                ReadinessReceipt {
                    visuals_rev: next_rev,
                    collision_rev: next_rev,
                },
            ) {
                CommitOutcome::Applied { revision } => {
                    if matches!(self.stroke_stack.last(), Some(StrokeKind::Owner)) {
                        self.stroke_stack.pop();
                    }
                    for (key, old) in prev {
                        match key {
                            TargetKey::TileCell { actor, x, y } => {
                                if let Some(tile) = old
                                    .value
                                    .strip_prefix("tile:")
                                    .and_then(|t| t.parse::<i32>().ok())
                                    && let Some(map) = level.maps.get_mut(&actor)
                                {
                                    let live = Arc::make_mut(map);
                                    live.set_tile(x as u32, y as u32, tile);
                                    level.touch_visual(&actor);
                                }
                            }
                            TargetKey::PropSlot { actor, .. } => {
                                self.pending_effects.push(Effect::SetColor {
                                    actor,
                                    color: old.value,
                                });
                            }
                            TargetKey::VoxelCell { .. } => {}
                        }
                    }
                    self.last_notice = format!("Undid stroke [rev {revision}]");
                    Ok(revision)
                }
                CommitOutcome::Conflict => {
                    if matches!(self.stroke_stack.last(), Some(StrokeKind::Owner)) {
                        self.stroke_stack.pop();
                    }
                    Err("Undo declined (Conflict): another edit touched those cells".into())
                }
                other => Err(format!(
                    "Undo declined ({other:?}): another edit touched those cells"
                )),
            }
        }

        /// Undoes the most recent stroke across tile, prop and voxel adapters.
        pub fn undo_command(
            &mut self,
            engine: &mut Engine,
            level: Option<&mut crate::tiles::Level>,
        ) -> Result<u64, String> {
            if !self.settings.is_enabled() {
                return Err(
                    "Workbench is disabled on this project: enable it in Project Settings".into(),
                );
            }
            match self.stroke_stack.last().cloned() {
                Some(StrokeKind::Voxel { plugin, edits }) => {
                    let payload = serde_json::json!({
                        "edits": edits
                            .iter()
                            .map(|(cell, prev, ver)| serde_json::json!({
                                "cell": cell,
                                "expected_version": ver,
                                "restore": prev,
                            }))
                            .collect::<Vec<_>>(),
                    });
                    let reply = match crate::plugins::call_workbench_op(
                        engine,
                        &plugin,
                        "paint_undo",
                        &payload,
                    ) {
                        Ok(reply) => reply,
                        Err(err) => {
                            if err.contains("Stale paint version") {
                                self.stroke_stack.pop();
                            }
                            return Err(err);
                        }
                    };
                    self.stroke_stack.pop();
                    // Rebind expected versions in the next older voxel stroke touching
                    // each restored cell so repeated voxel paints undo all the way back.
                    if let Some(applied) = reply.get("applied").and_then(|v| v.as_array()) {
                        for row in applied {
                            let Some(cell_arr) = row.get("cell").and_then(|v| v.as_array()) else {
                                continue;
                            };
                            if cell_arr.len() != 3 {
                                continue;
                            }
                            let (Some(x), Some(y), Some(z), Some(new_ver)) = (
                                cell_arr[0].as_i64(),
                                cell_arr[1].as_i64(),
                                cell_arr[2].as_i64(),
                                row.get("version").and_then(|v| v.as_u64()),
                            ) else {
                                continue;
                            };
                            let target = [x as i32, y as i32, z as i32];
                            for stroke in self.stroke_stack.iter_mut().rev() {
                                if let StrokeKind::Voxel {
                                    plugin: earlier_plugin,
                                    edits: earlier_edits,
                                } = stroke
                                    && *earlier_plugin == plugin
                                    && let Some((_, _, ver)) =
                                        earlier_edits.iter_mut().find(|(c, _, _)| *c == target)
                                {
                                    *ver = new_ver;
                                    break;
                                }
                            }
                        }
                    }
                    self.owner.revision += 1;
                    let rev = self.owner.revision;
                    self.last_notice = format!("Undid voxel stroke [rev {rev}]");
                    Ok(rev)
                }
                Some(StrokeKind::Owner) | None => {
                    if let Some(level) = level {
                        self.undo_top(level)
                    } else {
                        let mut dummy = crate::tiles::Level::default();
                        self.undo_top(&mut dummy)
                    }
                }
            }
        }
    }

    pub fn reset_seat0_motors() {
        use blockloom_core::physics::motor::{self, MotorOwner};
        for actor in motor::actors() {
            if let Some(spec) = motor::spec_of(&actor)
                && spec.owner == MotorOwner::Player
                && spec.player == 0
            {
                motor::reset_input_boundary(&actor);
            }
        }
    }

    /// Drains cosmetic prop color effects into `PendingEffects` on authority so
    /// both direct runs and integrated clients apply them cleanly.
    fn flush_workbench_effects(
        engine: NonSend<Engine>,
        mut wb: ResMut<WorkbenchHost>,
        mut effects: ResMut<crate::engine::PendingEffects>,
    ) {
        if wb.pending_effects.is_empty() {
            return;
        }
        if engine.authority {
            effects.0.append(&mut wb.pending_effects);
        } else {
            wb.pending_effects.clear();
        }
    }

    /// Handles `EditorMessage::Workbench(...)` on the runtime. When
    /// `emit_events` is false, updates local state without duplicating events
    /// already emitted by an authoritative integrated server.
    pub fn handle_command(
        engine: &mut Engine,
        wb: &mut WorkbenchHost,
        level: Option<&mut crate::tiles::Level>,
        encounters: Option<&mut crate::encounters::EncounterRuntime>,
        poses: &Query<(&ActorId, &Transform)>,
        cmd: WorkbenchCommand,
        emit_events: bool,
    ) {
        let send = |event: WorkbenchEvent| {
            if emit_events {
                crate::bridge::send(&RuntimeMessage::Workbench(event));
            }
        };
        match cmd {
            WorkbenchCommand::SetSaveBranch { branch } => {
                // branch switches are only allowed while stopped.
                if engine.running || engine.starting {
                    send(WorkbenchEvent::Notice {
                        message: "Cannot switch save branches while running: stop playback first"
                            .into(),
                        error: true,
                    });
                    return;
                }
                match branch
                    .as_deref()
                    .map(blockloom_core::save::normalize_branch)
                    .transpose()
                {
                    Ok(normalized) => {
                        let requested = normalized.flatten();
                        if requested.is_some()
                            && (!wb.settings.is_enabled()
                                || wb.settings.policy != WorkbenchPolicy::OwnerFork)
                        {
                            send(WorkbenchEvent::Notice {
                                message: "Save branches are disabled for this project: enable Workbench with OwnerFork policy in Project Settings"
                                    .into(),
                                error: true,
                            });
                            return;
                        }
                        engine.save_branch = requested;
                        crate::world::load_saved_data(engine);
                        if let Some(status) = wb.status(engine.save_branch.as_deref()) {
                            send(WorkbenchEvent::Status(status));
                        }
                    }
                    Err(message) => {
                        send(WorkbenchEvent::Notice {
                            message,
                            error: true,
                        });
                    }
                }
            }
            WorkbenchCommand::SetMode { create, region } => {
                if !wb.router.exposed() {
                    return;
                }
                if create {
                    let target = region.unwrap_or_else(|| "workspace".to_string());
                    let _ = wb.enter_create(&target, &HashSet::new(), &engine.prev_action_held);
                } else {
                    wb.leave_create(&HashSet::new());
                }
                if let Some(status) = wb.status(engine.save_branch.as_deref()) {
                    send(WorkbenchEvent::Status(status));
                }
            }
            WorkbenchCommand::RehearseEncounter {
                actor,
                subject,
                condition_ok,
            } => {
                if !wb.settings.allows_encounter_authoring() {
                    send(WorkbenchEvent::Notice {
                        message: "Encounter Zone rehearsal is disabled: enable Workbench and Encounter zones in Project Settings".into(),
                        error: true,
                    });
                    return;
                }
                if let Some(encounters) = encounters {
                    let rows = crate::encounters::rehearse_encounter(
                        engine,
                        encounters,
                        &actor,
                        &subject,
                        condition_ok,
                    );
                    let _ = poses;
                    send(WorkbenchEvent::RehearsalTrace { actor, rows });
                }
            }
            WorkbenchCommand::PaintTile { actor, x, y, tile } => {
                if let Some(level) = level {
                    match wb.paint_tile(level, &actor, x, y, tile) {
                        Ok(_) => {
                            if let Some(status) = wb.status(engine.save_branch.as_deref()) {
                                send(WorkbenchEvent::Status(status));
                            }
                        }
                        Err(message) => {
                            send(WorkbenchEvent::Notice {
                                message,
                                error: true,
                            });
                        }
                    }
                }
            }
            WorkbenchCommand::PaintProp { actor, color } => {
                match wb.paint_prop(engine, &actor, &color) {
                    Ok(_) => {
                        if let Some(status) = wb.status(engine.save_branch.as_deref()) {
                            send(WorkbenchEvent::Status(status));
                        }
                    }
                    Err(message) => {
                        send(WorkbenchEvent::Notice {
                            message,
                            error: true,
                        });
                    }
                }
            }
            WorkbenchCommand::PaintVoxel {
                plugin,
                color,
                edits,
            } => match wb.paint_voxel(engine, &plugin, &color, &edits) {
                Ok(_) => {
                    if let Some(status) = wb.status(engine.save_branch.as_deref()) {
                        send(WorkbenchEvent::Status(status));
                    }
                }
                Err(message) => {
                    send(WorkbenchEvent::Notice {
                        message,
                        error: true,
                    });
                }
            },
            WorkbenchCommand::UndoBrush => match wb.undo_command(engine, level) {
                Ok(_) => {
                    if let Some(status) = wb.status(engine.save_branch.as_deref()) {
                        send(WorkbenchEvent::Status(status));
                    }
                }
                Err(message) => {
                    send(WorkbenchEvent::Notice {
                        message,
                        error: true,
                    });
                }
            },
        }
    }

    fn live_mouse_names(buttons: &ButtonInput<MouseButton>) -> HashSet<String> {
        let mut out = HashSet::new();
        if buttons.pressed(MouseButton::Left) {
            out.insert("left".to_string());
        }
        if buttons.pressed(MouseButton::Right) {
            out.insert("right".to_string());
        }
        if buttons.pressed(MouseButton::Middle) {
            out.insert("middle".to_string());
        }
        out
    }

    fn live_all_pad_names(pads: &Query<&Gamepad>) -> HashSet<String> {
        let mut out = HashSet::new();
        for pad in pads.iter() {
            for button in GamepadButton::all() {
                if pad.pressed(button) {
                    out.insert(crate::world::pad_button_name(button));
                }
            }
        }
        out
    }

    /// Runs after `drain_preview_inputs` and before `ui_systems::canvas` and
    /// `world::back_button`, enforcing per-seat Create/Play routing.
    pub fn fence_workbench_input(
        engine: NonSend<Engine>,
        mut wb: ResMut<WorkbenchHost>,
        keys: Res<ButtonInput<KeyCode>>,
        mouse: Res<ButtonInput<MouseButton>>,
        pads: Query<&Gamepad>,
        touches: Res<Touches>,
        following: Option<Res<crate::server::Following>>,
        mut focus_events: MessageReader<bevy::window::WindowFocused>,
    ) {
        wb.consumed_escape_this_frame = false;
        if !engine.running || !wb.router.exposed() {
            focus_events.clear();
            return;
        }
        for event in focus_events.read() {
            if !event.focused {
                wb.router.blur();
                reset_seat0_motors();
                wb.needs_motor_reset_sync = true;
            } else {
                wb.router.regain_focus();
            }
        }
        let held_names: HashSet<String> = keys
            .get_pressed()
            .filter_map(crate::world::key_name_pub)
            .collect();
        if !wb.is_fenced() {
            wb.release_neutral_keys(&held_names);
        }

        // Toggle Create mode on F6; Escape leaves Create mode cleanly.
        let mut mode_changed = false;
        if keys.just_pressed(KeyCode::F6) {
            if wb.router.mode == SeatMode::Create {
                wb.leave_create(&held_names);
            } else {
                wb.enter_create("workspace", &held_names, &engine.prev_action_held);
            }
            mode_changed = true;
        } else if wb.router.mode == SeatMode::Create && keys.just_pressed(KeyCode::Escape) {
            wb.leave_create(&held_names);
            wb.consumed_escape_this_frame = true;
            mode_changed = true;
        }
        if mode_changed {
            let live_mouse = live_mouse_names(&mouse);
            let live_pads = live_all_pad_names(&pads);
            let live_touches: HashSet<u64> = touches.iter().map(|t| t.id()).collect();
            wb.fence_held_devices(&held_names, &live_mouse, &live_pads, &live_touches);
            if let Some(following) = following.as_deref() {
                following.editor(EditorMessage::Workbench(WorkbenchCommand::SetMode {
                    create: wb.router.mode == SeatMode::Create,
                    region: wb.router.region.clone(),
                }));
            }
        }
    }

    /// Maintains the lightweight opt-in Bevy UI Create shelf outside `UiManager`.
    pub fn sync_workbench_shelf(
        mut commands: Commands,
        engine: NonSend<Engine>,
        wb: Res<WorkbenchHost>,
        roots: Query<Entity, With<WorkbenchShelfRoot>>,
        mut texts: Query<&mut Text, With<WorkbenchShelfText>>,
    ) {
        let show = engine.running && wb.router.exposed() && wb.router.mode == SeatMode::Create;
        if !show {
            for entity in &roots {
                commands.entity(entity).despawn();
            }
            return;
        }
        let region = wb.router.region.as_deref().unwrap_or("workspace");
        let branch = engine.save_branch.as_deref().unwrap_or("author");
        let mode_label = match wb.settings.mode {
            WorkbenchMode::Off => "Off",
            WorkbenchMode::FixedBrush => "Cosmetic brush",
            WorkbenchMode::GraphAndBrush => "Brush and graph",
        };
        let banner = format!(
            "Create  |  {mode_label}  |  Region: {region}  |  Branch: {branch}  |  Undo: {}  |  {}  |  Esc: Return to play",
            wb.stroke_stack.len(),
            if wb.last_notice.is_empty() {
                "Ready"
            } else {
                &wb.last_notice
            }
        );
        if let Some(mut text) = texts.iter_mut().next() {
            if text.0 != banner {
                text.0 = banner;
            }
            return;
        }
        commands
            .spawn((
                WorkbenchShelfRoot,
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(8.0),
                    left: Val::Px(8.0),
                    right: Val::Px(8.0),
                    padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.11, 0.12, 0.14, 0.94)),
                BorderColor::all(Color::srgb(0.26, 0.28, 0.32)),
                GlobalZIndex(9000),
            ))
            .with_children(|parent| {
                parent.spawn((
                    WorkbenchShelfText,
                    Text::new(banner),
                    TextFont {
                        font_size: FontSize::Px(13.0),
                        ..default()
                    },
                    TextColor(Color::srgb(0.92, 0.93, 0.95)),
                ));
            });
    }

    pub fn register_simulation(app: &mut App) {
        app.init_resource::<WorkbenchHost>()
            .init_resource::<ClientWorkbenchMirror>()
            .add_systems(
                FixedUpdate,
                flush_workbench_effects
                    .in_set(SimStep::Verbs)
                    .in_set(crate::world::SimulationSet),
            );
    }

    pub fn register_presentation(app: &mut App) {
        app.add_systems(
            Update,
            (
                fence_workbench_input
                    .after(crate::preview::drain_preview_inputs)
                    .before(crate::ui_systems::canvas)
                    .before(crate::world::back_button),
                sync_workbench_shelf.after(crate::world::pump_editor),
            ),
        );
    }
}

#[cfg(feature = "workbench")]
pub use enabled::*;

#[cfg(not(feature = "workbench"))]
mod disabled {
    use super::*;
    use crate::engine::{ActorId, Engine};
    use blockloom_core::project::Project;
    use blockloom_protocol::WorkbenchCommand;

    #[derive(Resource, Default)]
    pub struct WorkbenchHost;

    impl WorkbenchHost {
        pub fn sync_from_project(&mut self, _project: &Project, _world_epoch: u64) {}
        pub fn reset_on_stop(&mut self) {}
        pub fn is_fenced(&self) -> bool {
            false
        }
        pub fn is_exposed(&self) -> bool {
            false
        }
        pub fn is_key_fenced(&self, _key: &str) -> bool {
            false
        }
        pub fn is_mouse_fenced(&self, _button: &str) -> bool {
            false
        }
        pub fn is_pad0_fenced(&self, _button: &str) -> bool {
            false
        }
        pub fn is_touch_fenced(&self, _id: u64) -> bool {
            false
        }
        pub fn record_raw_inputs(
            &mut self,
            _keys: &std::collections::HashSet<String>,
            _mouse: &std::collections::HashSet<String>,
            _pad0: &std::collections::HashSet<String>,
            _touches: &std::collections::HashSet<u64>,
        ) {
        }
        pub fn fence_action(&mut self, _action_lower: &str) {}
        pub fn check_action_fenced(&mut self, _action_lower: &str, _raw_held: bool) -> bool {
            false
        }
        pub fn take_neutral_server_sync(&mut self) -> bool {
            false
        }
        pub fn take_motor_reset_sync(&mut self) -> bool {
            false
        }
        pub fn consumed_escape(&self) -> bool {
            false
        }
        pub fn live_mode_overlay(&self) -> Option<(String, String, Option<String>)> {
            None
        }
        pub fn frozen_or_live_view(
            &mut self,
            live: crate::server::SeatView,
        ) -> crate::server::SeatView {
            live
        }
        pub fn status(&self, _save_branch: Option<&str>) -> Option<WorkbenchRuntimeStatus> {
            None
        }
    }

    pub fn reset_seat0_motors() {}

    pub fn handle_command(
        _engine: &mut Engine,
        _wb: &mut WorkbenchHost,
        _level: Option<&mut crate::tiles::Level>,
        _encounters: Option<&mut crate::encounters::EncounterRuntime>,
        _poses: &Query<(&ActorId, &Transform)>,
        _cmd: WorkbenchCommand,
        _emit_events: bool,
    ) {
    }

    pub fn register_simulation(app: &mut App) {
        app.init_resource::<WorkbenchHost>()
            .init_resource::<ClientWorkbenchMirror>();
    }

    pub fn register_presentation(_app: &mut App) {}
}

#[cfg(not(feature = "workbench"))]
pub use disabled::*;

#[cfg(all(test, feature = "workbench"))]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::server::SeatView;
    use blockloom_core::material::Tilemap;
    use blockloom_core::project::{Actor, Project};
    use blockloom_core::scene::{Mode, Visual};
    use blockloom_core::workbench::{WorkbenchMode, WorkbenchSettings};
    use std::collections::{HashMap, HashSet};

    #[test]
    fn sealed_mode_exposes_no_create_mode_or_brush_routes() {
        let project = Project::starter("Sealed", Mode::TwoD);
        let mut wb = WorkbenchHost::default();
        wb.sync_from_project(&project, 1);
        assert!(!wb.is_exposed());
        assert!(!wb.is_fenced());
        assert!(!wb.enter_create("workspace", &HashSet::new(), &HashMap::new()));
        let mut level = crate::tiles::Level::seed(&project);
        assert!(wb.paint_tile(&mut level, "any", 0, 0, 1).is_err());
    }

    #[test]
    fn input_fence_suppresses_charged_release_and_freezes_seat_view() {
        let mut project = Project::starter("Fence", Mode::ThreeD);
        project.workbench = WorkbenchSettings {
            mode: WorkbenchMode::FixedBrush,
            strict_input_fence: true,
            ..Default::default()
        };
        let mut wb = WorkbenchHost::default();
        wb.sync_from_project(&project, 1);
        assert!(wb.is_exposed());

        let mut held = HashSet::from(["space".to_string()]);
        let prev = HashMap::from([("jump".to_string(), true)]);
        assert!(wb.enter_create("workspace", &held, &prev));
        assert!(wb.is_fenced());
        assert!(wb.take_neutral_server_sync());
        assert!(wb.is_key_fenced("space"));
        assert!(wb.is_key_fenced("f6"));
        assert!(wb.is_key_fenced("escape"));

        // Moving Create camera does not change the frozen SeatView yaw.
        let initial_view = SeatView {
            yaw: Some(0.5),
            facing: None,
        };
        assert_eq!(wb.frozen_or_live_view(initial_view.clone()), initial_view);
        let moved_view = SeatView {
            yaw: Some(2.4),
            facing: None,
        };
        assert_eq!(wb.frozen_or_live_view(moved_view.clone()), initial_view);

        // Exiting Create while Jump is still held keeps Jump fenced until neutral.
        wb.leave_create(&held);
        assert!(!wb.is_fenced());
        assert!(
            wb.check_action_fenced("jump", true),
            "still held: suppressed"
        );
        assert!(
            wb.check_action_fenced("jump", false),
            "neutral frame: suppressed and cleared"
        );
        assert!(
            !wb.check_action_fenced("jump", true),
            "fresh press after neutral passes"
        );

        // Releasing keys clears key fence; SeatView tracks live camera again.
        held.clear();
        wb.release_neutral_keys(&held);
        assert!(!wb.is_key_fenced("space"));
        assert_eq!(wb.frozen_or_live_view(moved_view.clone()), moved_view);
    }

    #[test]
    fn cosmetic_tile_paint_and_undo_keep_colliders_and_query_revisions_untouched() {
        let mut project = Project::starter("TilePaint", Mode::TwoD);
        project.workbench = WorkbenchSettings {
            mode: WorkbenchMode::FixedBrush,
            approved_tiles: vec![0, 2],
            ..Default::default()
        };
        let mut tilemap = Tilemap::default();
        tilemap.resize(4, 4);
        tilemap.set_tile(1, 1, 0);
        let map_actor = Actor::new("Ground", Visual::Tilemap { tilemap });
        let map_id = map_actor.id.clone();
        project.actors = vec![map_actor];

        let mut level = crate::tiles::Level::seed(&project);
        let mut wb = WorkbenchHost::default();
        wb.sync_from_project(&project, 1);

        // Disapproved tile is refused before any mutation.
        assert!(wb.paint_tile(&mut level, &map_id, 1, 1, 5).is_err());

        // Approved cosmetic paint updates tile visually via visual_dirty only.
        let rev1 = wb.paint_tile(&mut level, &map_id, 1, 1, 2).unwrap();
        assert_eq!(rev1, 1);
        assert_eq!(level.maps[&map_id].tile_at(1, 1), Some(2));
        assert!(level.is_visual_dirty(&map_id));
        assert!(!level.is_collider_dirty(&map_id));
        assert_eq!(level.query_revision(&map_id), 0);

        // Undo restores tile with a monotonically advancing revision, still visual-only.
        let rev2 = wb.undo_top(&mut level).unwrap();
        assert_eq!(rev2, 2);
        assert_eq!(level.maps[&map_id].tile_at(1, 1), Some(0));
        assert!(level.is_visual_dirty(&map_id));
        assert!(!level.is_collider_dirty(&map_id));
        assert_eq!(level.query_revision(&map_id), 0);
    }

    fn review_map(solid: bool) -> (WorkbenchHost, crate::tiles::Level, String) {
        let mut project = Project::starter("TilePaint", Mode::TwoD);
        project.workbench = WorkbenchSettings {
            mode: WorkbenchMode::FixedBrush,
            ..Default::default()
        };
        let mut tilemap = Tilemap::default();
        tilemap.solid = solid;
        tilemap.resize(4, 4);
        tilemap.set_tile(1, 1, 0);
        let a = Actor::new("Ground", Visual::Tilemap { tilemap });
        let id = a.id.clone();
        project.actors = vec![a];
        let level = crate::tiles::Level::seed(&project);
        let mut wb = WorkbenchHost::default();
        wb.sync_from_project(&project, 1);
        (wb, level, id)
    }

    #[test]
    fn review_repaint_after_game_change_applies() {
        let (mut wb, mut level, id) = review_map(false);
        wb.paint_tile(&mut level, &id, 1, 1, 2).unwrap();
        std::sync::Arc::make_mut(level.maps.get_mut(&id).unwrap()).set_tile(1, 1, 3);
        let r = wb.paint_tile(&mut level, &id, 1, 1, 2);
        assert!(r.is_ok(), "repaint should succeed after game edit: {r:?}");
        assert_eq!(level.maps[&id].tile_at(1, 1), Some(2));
    }

    #[test]
    fn review_undo_does_not_clobber_game_change() {
        let (mut wb, mut level, id) = review_map(false);
        wb.paint_tile(&mut level, &id, 1, 1, 2).unwrap();
        std::sync::Arc::make_mut(level.maps.get_mut(&id).unwrap()).set_tile(1, 1, 3);
        let r = wb.undo_top(&mut level);
        assert!(
            r.is_err(),
            "undo must conflict when gameplay changed the tile"
        );
        assert_eq!(level.maps[&id].tile_at(1, 1), Some(3));
    }

    #[test]
    fn review_cosmetic_paint_keeps_solidity() {
        let (mut wb, mut level, id) = review_map(true);
        let before = level.maps[&id].solid_rects();
        let r = wb.paint_tile(&mut level, &id, 1, 1, -1);
        assert!(r.is_err(), "erasing a solid tile must be refused");
        let after = level.maps[&id].solid_rects();
        assert_eq!(before.len(), after.len());
        assert!(!level.is_collider_dirty(&id));
    }

    #[test]
    fn cosmetic_prop_paint_and_undo_emit_real_color_effects() {
        let mut project = Project::starter("PropPaint", Mode::ThreeD);
        project.workbench = WorkbenchSettings {
            mode: WorkbenchMode::FixedBrush,
            ..Default::default()
        };
        let prop = Actor::new(
            "Crate",
            Visual::Cuboid {
                color: "#224466".into(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let prop_id = prop.id.clone();
        project.actors = vec![prop];
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = project.clone();

        let mut wb = WorkbenchHost::default();
        wb.sync_from_project(&project, 1);
        wb.paint_prop(&engine, &prop_id, "#CC8800").unwrap();
        assert_eq!(
            wb.pending_effects.pop(),
            Some(blockloom_core::vm::Effect::SetColor {
                actor: prop_id.clone(),
                color: "#CC8800".into(),
            })
        );

        let mut level = crate::tiles::Level::default();
        wb.undo_top(&mut level).unwrap();
        assert_eq!(
            wb.pending_effects.pop(),
            Some(blockloom_core::vm::Effect::SetColor {
                actor: prop_id,
                color: "#224466".into(),
            })
        );
    }

    #[test]
    fn prop_paint_rejects_invalid_color() {
        let mut project = Project::starter("PropPaint", Mode::ThreeD);
        project.workbench = WorkbenchSettings {
            mode: WorkbenchMode::FixedBrush,
            ..Default::default()
        };
        let prop = Actor::new(
            "Crate",
            Visual::Cuboid {
                color: "#224466".into(),
                size: [1.0, 1.0, 1.0],
            },
        );
        let prop_id = prop.id.clone();
        project.actors = vec![prop];
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = project.clone();

        let mut wb = WorkbenchHost::default();
        wb.sync_from_project(&project, 1);
        assert!(wb.paint_prop(&engine, &prop_id, "not a color").is_err());
    }

    #[test]
    fn repeated_tile_paint_on_same_cell_undoes_all_the_way_back() {
        let (mut wb, mut level, id) = review_map(false);
        wb.paint_tile(&mut level, &id, 1, 1, 1).unwrap();
        wb.paint_tile(&mut level, &id, 1, 1, 2).unwrap();
        assert_eq!(level.maps[&id].tile_at(1, 1), Some(2));
        wb.undo_top(&mut level).unwrap();
        assert_eq!(level.maps[&id].tile_at(1, 1), Some(1));
        wb.undo_top(&mut level).unwrap();
        assert_eq!(level.maps[&id].tile_at(1, 1), Some(0));
    }

    #[cfg(feature = "plugins")]
    #[test]
    fn voxel_repaint_and_double_undo_restores_previous_color_then_clears() {
        use blockloom_plugin_api::record::PluginRecord;
        use blockloom_plugin_host::module::CodeModule;
        use blockloom_plugin_host::native::NativeModule;
        use blockloom_plugin_host::world::{Preloaded, WorldPlugins};
        use serde_json::json;

        const ID: &str = "com.blockworked.voxel";
        let module = unsafe {
            NativeModule::from_entry(
                blockloom_voxel::blockloom_plugin_entry_v1,
                Default::default(),
                blockloom_plugin_host::native::default_services("0.0.1".to_string()),
            )
        }
        .unwrap();
        let world = WorldPlugins::with_modules(vec![Preloaded {
            id: ID.to_string(),
            module: CodeModule::Native(module),
            hooks: vec![],
            blocks: vec![],
        }])
        .unwrap();

        let mut project = Project::starter("VoxelPaint", Mode::ThreeD);
        project.workbench = WorkbenchSettings {
            mode: WorkbenchMode::FixedBrush,
            ..Default::default()
        };
        project.plugin_resources.push(PluginRecord::new(
            ID,
            "world",
            1,
            json!({"preset": "empty", "size": [32, 16, 32]}),
        ));
        let (_tx, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, Mode::ThreeD);
        engine.project = project.clone();
        crate::plugins::install(&mut engine, world);

        // Place a solid stone voxel at [5, 4, 5].
        crate::plugins::call_workbench_op(
            &mut engine,
            ID,
            "set",
            &json!({"x": 5, "y": 4, "z": 5, "material": 1}),
        )
        .unwrap();

        let mut wb = WorkbenchHost::default();
        wb.sync_from_project(&project, 1);

        // First paint: #112233 -> [17, 34, 51].
        let p0 = crate::plugins::call_workbench_op(
            &mut engine,
            ID,
            "paint_preview",
            &json!({"cells": [[5, 4, 5]]}),
        )
        .unwrap();
        let v0 = p0["cells"][0]["version"].as_u64().unwrap();
        wb.paint_voxel(&mut engine, ID, "#112233", &[([5, 4, 5], v0)])
            .unwrap();

        // Second paint on the same cell: #F0C828 -> [240, 200, 40].
        let p1 = crate::plugins::call_workbench_op(
            &mut engine,
            ID,
            "paint_preview",
            &json!({"cells": [[5, 4, 5]]}),
        )
        .unwrap();
        let v1 = p1["cells"][0]["version"].as_u64().unwrap();
        wb.paint_voxel(&mut engine, ID, "#F0C828", &[([5, 4, 5], v1)])
            .unwrap();

        // First undo must restore [17, 34, 51], not wipe to null.
        wb.undo_command(&mut engine, None).unwrap();
        let after_first = crate::plugins::call_workbench_op(
            &mut engine,
            ID,
            "paint_preview",
            &json!({"cells": [[5, 4, 5]]}),
        )
        .unwrap();
        assert_eq!(after_first["cells"][0]["paint"], json!([17, 34, 51]));

        // Second undo must succeed and clear back to null.
        wb.undo_command(&mut engine, None).unwrap();
        let after_second = crate::plugins::call_workbench_op(
            &mut engine,
            ID,
            "paint_preview",
            &json!({"cells": [[5, 4, 5]]}),
        )
        .unwrap();
        assert!(after_second["cells"][0]["paint"].is_null());
    }
}
