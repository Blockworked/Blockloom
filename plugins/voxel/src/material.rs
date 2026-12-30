//! One fixed-step, supported cube transition on the existing terrain owner.

mod blocks;

use crate::{
    Host, Surface, Value, World,
    edit::transfer::Transfer,
    grid::{Block, Grid, SECTION, TILE, patch::Payload},
    json,
    registry::BlockModel,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

type Cell = [i32; 3];

/// Signed 16-cell mesh tile addresses and shape revisions, in coordinate order.
pub type TileRevisions = Vec<(Cell, u64)>;

/// Replace a cube in place or move it one horizontal cell. IDs are palette IDs.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainChange {
    pub from: Cell,
    pub to: Cell,
    pub before: Block,
    pub after: Block,
}

/// A transient read set for one native fixed frontier, never a save or a command ID.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainCut {
    pub change: TerrainChange,
    pub session: [u8; 16],
    pub epoch: u64,
    pub generation: u64,
    pub revision: u64,
    pub fixed_tick: u64,
    pub installed: TileRevisions,
}

/// Grid accepted, geometry submitted. Poll the host before using the new support.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainPublication {
    pub cut: TerrainCut,
    pub revision: u64,
    pub submitted: TileRevisions,
}

/// Deliver `effects` with this step. A repeated cut has no effects.
#[must_use]
#[derive(Debug, Serialize)]
pub struct Submission {
    pub publication: TerrainPublication,
    pub effects: Vec<Value>,
    pub repeated: bool,
}

#[derive(Debug, Serialize)]
pub struct Refusal {
    pub status: &'static str,
    pub reason: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Refusal {}

fn refuse(status: &'static str, reason: impl Into<String>) -> Refusal {
    Refusal {
        status,
        reason: reason.into(),
    }
}

fn stale() -> Refusal {
    refuse(
        "stale",
        "Material site changed: probe the current fixed tick again",
    )
}

fn unloaded(cell: Cell) -> Refusal {
    refuse(
        "unloaded",
        format!("Unavailable site at {cell:?}: load the complete bank and its neighbours"),
    )
}

fn pending() -> Refusal {
    refuse(
        "not_ready",
        "Terrain is pending: wait for native collider installation",
    )
}

impl World {
    fn plain_cube(&self, id: Block) -> bool {
        self.palette.get(id).is_some()
            && self.grid.block_stops(id)
            && self.registry.get(id).is_none_or(|d| {
                d.collide
                    && !d.replaceable
                    && !d.falls
                    && d.fluid.is_none()
                    && d.random.is_empty()
                    && d.entity.is_none()
                    && matches!(d.model, BlockModel::Cube)
            })
    }

    fn material_site(&self, change: TerrainChange) -> Result<BTreeSet<Cell>, Refusal> {
        let TerrainChange {
            from,
            to,
            before,
            after,
        } = change;
        if self.preview
            || self.sync.replica.is_some()
            || !self.solid
            || self.surface != Surface::Cubes
            || self.settings.packed_terrain
            || self.settings.gpu_meshing
            || self.shift != [0; 3]
            || cfg!(any(target_arch = "wasm32", target_os = "android"))
        {
            return Err(refuse(
                "unsupported",
                "Material terrain needs a native host: use unshifted solid cubes with ordinary CPU meshing",
            ));
        }
        if from[1] != to[1]
            || from[0]
                .abs_diff(to[0])
                .saturating_add(from[2].abs_diff(to[2]))
                > 1
            || (from == to && before == after)
        {
            return Err(refuse(
                "rejected",
                "Invalid move: change the state in place or move one horizontal cell",
            ));
        }
        if !self.plain_cube(before)
            || !self.plain_cube(after)
            || crate::rigid::density(self, before) != crate::rigid::density(self, after)
        {
            return Err(refuse(
                "rejected",
                "Incompatible material: choose plain, fixed cubes of equal density",
            ));
        }
        let depth = from[1].checked_sub(self.settings.anchor_y);
        if !depth.is_some_and(|n| (1..=64).contains(&n)) {
            return Err(refuse(
                "unsupported",
                "No local anchor: place the site 1 to 64 cells above anchor_y",
            ));
        }

        let loaded = |at: Cell| {
            self.grid.contains(at)
                && self.grid.resident_at(at)
                && (!self.settings.streamed
                    || self.visible.contains(&at.map(|c| c.div_euclid(SECTION))))
        };
        let mut tiles = BTreeSet::new();
        let (min, max) = self.grid.section_bounds();
        for [x, y, z] in [from, to] {
            let cell = [x, y, z];
            if !loaded(cell) {
                return Err(unloaded(cell));
            }
            let payload = self.grid.capture(cell);
            if payload.block != if cell == from { before } else { 0 } {
                return Err(if cell == from {
                    stale()
                } else {
                    refuse("occupied", "Occupied destination: choose an empty cell")
                });
            }
            if payload.contents.is_some()
                || payload.shape.is_some()
                || (cell == from && !self.grid.is_full(cell))
                || (cell == to && self.grid.shape_of(cell, after) != crate::Shape::Cube)
                || payload.color.is_some()
                || payload.density.is_some()
                || payload.source.is_some()
                || self.entities.peek(cell).is_some()
                || self.ticks.spout(cell).is_some()
                || self.ticks.due_at(cell).is_some()
            {
                return Err(refuse(
                    "rejected",
                    "Stored data or pending tick: use a plain, idle cell",
                ));
            }
            for axis in 0..3 {
                for sign in [-1, 1] {
                    let mut next = cell;
                    next[axis] += sign;
                    if !loaded(next) {
                        return Err(unloaded(next));
                    }
                }
            }
            if from != to && self.grid.get([x, y + 1, z]) != 0 {
                return Err(refuse("occupied", "Covered site: use a clear top layer"));
            }
            for h in self.settings.anchor_y..y {
                let at = [x, h, z];
                if !loaded(at) {
                    return Err(unloaded(at));
                }
                if !self.plain_cube(self.grid.get(at)) || !self.grid.is_full(at) {
                    return Err(refuse(
                        "unsupported",
                        format!("Missing support at {at:?}: use a full column down to anchor_y"),
                    ));
                }
                tiles.insert(at.map(|c| c.div_euclid(TILE)));
            }
            // Include the mesher's diagonal halo, even across signed section seams.
            Grid::mesh_tiles(cell, |page, bit| {
                if (0..3).all(|a| (min[a]..max[a]).contains(&page[a])) {
                    tiles.insert(crate::coverage::address(
                        page,
                        bit.trailing_zeros() as usize,
                    ));
                }
            });
        }
        for &tile in &tiles {
            let at = tile.map(|t| t * TILE);
            let page = at.map(|c| c.div_euclid(SECTION));
            if !loaded(at) {
                return Err(unloaded(at));
            }
            if self.pending.contains(&page) {
                return Err(pending());
            }
        }
        if self.grid.dirty_bounds().is_some() || self.coverage.epoch == 0 {
            return Err(pending());
        }
        Ok(tiles)
    }

    fn material_shapes(
        &mut self,
        host: &Host,
        tiles: &BTreeSet<Cell>,
    ) -> Result<(u64, TileRevisions), Refusal> {
        let world = host
            .call_json("world.mesh_installation", &json!({"material":true}))
            .map_err(|_| pending())?;
        let fixed_tick = world["tick"]
            .as_u64()
            .filter(|t| *t > 0)
            .ok_or_else(pending)?;
        if world["mesh_before_solve"] != 1 {
            return Err(refuse(
                "unsupported",
                "Missing fixed terrain publication: use a matching native desktop player",
            ));
        }
        if world["ordinary_frame"] != true {
            return Err(refuse(
                "unsupported",
                "Material terrain needs a fixed world frame: use a native scene without active frame crossings",
            ));
        }
        if world["epoch"].as_u64() != Some(self.coverage.epoch)
            || self.material_session.is_none()
            || world["session"] != json!(self.material_session)
        {
            return Err(stale());
        }
        let mut installed = Vec::with_capacity(tiles.len());
        for &tile in tiles {
            let (revision, tick) = self
                .coverage
                .confirm(tile, |req| {
                    host.call_json("world.mesh_installation", req).ok()
                })
                .ok_or_else(pending)?;
            if fixed_tick != tick {
                return Err(stale());
            }
            installed.push((tile, revision));
        }
        Ok((fixed_tick, installed))
    }

    /// Check a static support column and all affected collider tiles.
    pub fn material_probe(
        &mut self,
        host: &Host,
        change: TerrainChange,
    ) -> Result<TerrainCut, Refusal> {
        let tiles = self.material_site(change)?;
        let (fixed_tick, installed) = self.material_shapes(host, &tiles)?;
        Ok(TerrainCut {
            change,
            session: self.material_session.ok_or_else(stale)?,
            epoch: self.coverage.epoch,
            generation: self.lod_generation,
            revision: self.grid.revision(),
            fixed_tick,
            installed,
        })
    }

    pub(super) fn check_shared_save(&self, host: &Host) -> Result<u64, crate::Error> {
        let tick = crate::assembly::material::support(host)?;
        if self.settings.persistent
            || self.settings.streamed
            || self.settings.gpu_meshing
            || self.settings.packed_terrain
            || self.preview
            || self.sync.replica.is_some()
            || !self.solid
            || self.surface != Surface::Cubes
            || self.shift != [0; 3]
            || self.material_session.is_none()
            || self.coverage.epoch == 0
        {
            return Err(crate::Error::new(
                "Incompatible shared save: use one solid nonstreamed cube world with CPU meshes and VOXEL persistence off",
            ));
        }
        Ok(tick)
    }

    /// A shared copy has no journal that can replay a delayed body or tile.
    pub(super) fn shared_tick(&mut self, host: &Host) -> Result<u64, crate::Error> {
        let tick = self.check_shared_save(host)?;
        let wait = || {
            crate::Error::new(
                "Shared save is unsettled: wait for all terrain colliders and dynamic bodies to install",
            )
        };
        if !self.shared_save
            || tick == 0
            || !self.pending.is_empty()
            || !self.partial.is_empty()
            || self.grid.dirty_bounds().is_some()
            || !self.fragments.is_empty()
            || !self.joints.is_empty()
            || self.assemblies.values().any(|body| {
                body.authority != crate::assembly::Authority::Dynamic
                    || body.solver_tick != tick
                    || body.trip.is_some()
                    || !body.seats.is_empty()
            })
        {
            return Err(wait());
        }
        let tiles = self.coverage.addresses().collect();
        let (installed, _) = self.material_shapes(host, &tiles).map_err(|_| wait())?;
        if tick != installed {
            return Err(wait());
        }
        Ok(tick)
    }

    fn check_placement(&self, host: &Host, change: TerrainChange) -> Result<(), Refusal> {
        let TerrainChange { from, to, .. } = change;
        // A zero-travel cast checks the live scope. Leave floor contact out of the box.
        let center = [0, 1, 2].map(|i| self.origin[i] + (to[i] as f32 + 0.5) * self.voxel);
        if (0..3).any(|i| {
            let scale = self.origin[i].abs() + (to[i] as f32 + 0.5).abs() * self.voxel;
            !center[i].is_finite() || scale * f32::EPSILON > self.voxel * 0.0001
        }) {
            return Err(refuse(
                "unsupported",
                "Insufficient position precision: move the site closer to the origin",
            ));
        }
        let half = [self.voxel * 0.4995; 3];
        let cast = json!({"shape":"box","from":center,"to":center,"half":half,"require_live":true});
        let answer = host.call_json("physics.cast", &cast).map_err(|_| {
            refuse(
                "not_ready",
                "No native placement query: retry in the fixed simulation step",
            )
        })?;
        if answer["live"] != true || !answer["hit"].is_boolean() {
            return Err(pending());
        }
        if from != to && answer["hit"] == true {
            return Err(refuse(
                "occupied",
                "A collider is in the destination: clear the site and retry",
            ));
        }
        Ok(())
    }

    fn current_publication(&self, publication: &TerrainPublication) -> bool {
        self.sync.replica.is_none()
            && !self.preview
            && Some(publication.cut.session) == self.material_session
            && publication.cut.epoch == self.coverage.epoch
            && publication.cut.generation == self.lod_generation
            && publication.revision == self.grid.revision()
            && publication
                .submitted
                .iter()
                .all(|&(tile, revision)| revision > 0 && self.coverage.submitted(tile) == revision)
    }

    /// Revalidate the read set and emit the complete mesh batch with the transfer.
    pub fn material_transition(
        &mut self,
        host: &Host,
        expected: TerrainCut,
    ) -> Result<Submission, Refusal> {
        if let Some(previous) = self.history.material.as_deref()
            && previous.cut == expected
            && self.current_publication(previous)
        {
            return Ok(Submission {
                publication: previous.clone(),
                effects: Vec::new(),
                repeated: true,
            });
        }
        if expected.revision != self.grid.revision()
            || expected.generation != self.lod_generation
            || expected.epoch != self.coverage.epoch
            || expected.revision.checked_add(2).is_none()
            || self.material_probe(host, expected.change)? != expected
        {
            return Err(stale());
        }
        if let Some(previous) = self.history.material.as_deref()
            && self.current_publication(previous)
        {
            // Reserve one publication at a time while its shapes are in flight.
            let previous = previous.clone();
            self.material_installed(host, &previous)?;
        }
        let TerrainChange {
            from, to, after, ..
        } = expected.change;
        let mut transfer = Transfer::new(self);
        let busy = |e: crate::Error| refuse("busy", e.message);
        self.check_placement(host, expected.change)?;
        if from != to {
            transfer
                .stage(self, from, Payload::whole(0), None, None)
                .map_err(busy)?;
        }
        transfer
            .stage(self, to, Payload::whole(after), None, None)
            .map_err(busy)?;
        let mut effects = transfer.commit(self).map_err(busy)?;
        // Include disappearing groups. A removed final member has no replacement mesh.
        let names: BTreeSet<_> = effects
            .iter()
            .filter(|e| matches!(e["effect"].as_str(), Some("mesh" | "remove_mesh")))
            .filter_map(|e| e["name"].as_str())
            .collect();
        let fixed = json!({"effect":"mesh_before_solve","names":names});
        effects.push(fixed);
        let submitted = expected
            .installed
            .iter()
            .map(|&(tile, _)| (tile, self.coverage.submitted(tile)))
            .collect();
        let publication = TerrainPublication {
            cut: expected,
            revision: self.grid.revision(),
            submitted,
        };
        self.history.material = Some(Box::new(publication.clone()));
        Ok(Submission {
            publication,
            effects,
            repeated: false,
        })
    }

    /// Confirm the submitted colliders on a later fixed tick with the host.
    pub fn material_installed(
        &mut self,
        host: &Host,
        publication: &TerrainPublication,
    ) -> Result<u64, Refusal> {
        let cut = &publication.cut;
        if self.history.material.as_deref() != Some(publication)
            || !self.current_publication(publication)
        {
            return Err(stale());
        }
        let tiles = publication.submitted.iter().map(|&(at, _)| at).collect();
        let (tick, installed) = self.material_shapes(host, &tiles)?;
        if installed != publication.submitted {
            return Err(stale());
        }
        if tick <= cut.fixed_tick {
            return Err(pending());
        }
        Ok(tick)
    }

    /// Reopen by observing the two current sites. This cannot attest to a past command.
    pub fn material_present(&mut self, host: &Host, change: TerrainChange) -> Result<u64, Refusal> {
        let TerrainChange {
            from,
            to,
            before,
            after,
        } = change;
        let inverse = TerrainChange {
            from: to,
            to: from,
            before: after,
            after: before,
        };
        self.material_probe(host, inverse).map(|cut| cut.fixed_tick)
    }

    pub(super) fn material_op(
        &mut self,
        host: &Host,
        op: &str,
        args: Value,
    ) -> Result<Value, crate::Error> {
        fn request<T: for<'de> Deserialize<'de>>(args: Value) -> Result<T, crate::Error> {
            crate::serde_json_from(args).map_err(|why| {
                crate::Error::bad_argument(format!(
                    "Invalid material input ({why}): use a change or a complete native receipt"
                ))
            })
        }
        let result = match op {
            "material_probe" | "material_present" if args.get("direction").is_some() => {
                return self.probe_block(host, &args, op == "material_present");
            }
            "material_present" => {
                return Ok(json!({"value":self.material_present(host, request(args)?).is_ok()}));
            }
            "material_installed" if args.get("receipt").is_some() => {
                return Ok(json!({"value":self.status_block(host, &args["receipt"])}));
            }
            "material_probe" => self
                .material_probe(host, request(args)?)
                .map(|cut| json!({"status":"ready","cut":cut})),
            "material_transition" => {
                let cut = match args.get("receipt") {
                    Some(receipt) => blocks::read_cut(receipt)?,
                    None => request(args)?,
                };
                self.material_transition(host, cut).map(|out| {
                    let status = if out.repeated {
                        "duplicate"
                    } else {
                        "accepted"
                    };
                    json!({"status":status,"publication":out.publication,"effects":out.effects})
                })
            }
            _ => self
                .material_installed(host, &request(args)?)
                .map(|tick| json!({"status":"installed","fixed_tick":tick})),
        };
        Ok(result.unwrap_or_else(|e| json!(e)))
    }
}

#[test]
fn a_shared_save_without_a_tank_also_pins_the_resolved_collision_settings() {
    let world = |collide| {
        World::new(&crate::Settings {
            preset: "empty".into(),
            blocks: vec![json!({"name":"support","id":20,"collide":collide}).to_string()],
            ..Default::default()
        })
        .unwrap()
    };
    let mut source = world(true);
    source.shared_save = true;
    let saved = source.try_checkpoint().unwrap();
    assert!(crate::decode_checkpoint(&source, saved.clone()).is_ok());
    let mut changed = world(false);
    // Existing unpaired saves keep their palette migration policy.
    assert!(crate::decode_checkpoint(&changed, saved.clone()).is_ok());
    changed.shared_save = true;
    assert!(crate::decode_checkpoint(&changed, saved.clone()).is_err());
    source.settings.palette_density = vec![2., 1.];
    assert!(crate::decode_checkpoint(&source, saved).is_err());
}
