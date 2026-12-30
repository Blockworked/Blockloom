//! Admission, history and publication for bounded cubic strokes.

mod member;
mod plan;
mod request;
mod rule;
mod stamp;
pub(crate) mod transfer;
pub(super) use stamp::{Outline, prefab_stamp};

use crate::{
    Surface, Value, World,
    entities::BlockEntity,
    grid::{SECTION, TILE, patch::Payload},
    json,
    ticks::patch::{Sample, Wake},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Cell = [i32; 3];
const HISTORY_CELLS: usize = 4096;
const HISTORY_STEPS: usize = 32;
const RECENT_ATTEMPTS: usize = 32;
const MAX_TILES: usize = 64;
const MAX_PENDING_TILES: u32 = 256;

#[derive(Debug)]
struct Failure {
    status: &'static str,
    cell: Option<Cell>,
    reason: String,
}

impl Failure {
    fn report(self) -> Value {
        json!({"status":self.status,"cell":self.cell,"reason":self.reason,"changed":0})
    }

    fn invalid(reason: impl Into<String>) -> Self {
        Self {
            status: "rejected",
            cell: None,
            reason: reason.into(),
        }
    }
    fn at(status: &'static str, cell: Cell, reason: impl Into<String>) -> Self {
        Self {
            status,
            cell: Some(cell),
            reason: reason.into(),
        }
    }
    fn stale(cell: Cell) -> Self {
        Self::at("stale", cell, "The target changed: pick it again")
    }
    fn unloaded(cell: Cell) -> Self {
        Self::at("unloaded", cell, "Cell not resident: move closer and retry")
    }
    fn large() -> Self {
        Self::invalid(
            "Invalid stroke size: use 1 to 2048 cell visits within 64 mesh tiles and 256 cells per axis",
        )
    }
    fn busy() -> Self {
        Self {
            status: "busy",
            cell: None,
            reason: "Too much pending work: wait for the queues or use a smaller stroke".into(),
        }
    }
}

#[derive(Clone, PartialEq)]
struct Full {
    data: Payload,
    entity: Option<BlockEntity>,
    spout: Option<(crate::grid::Block, u64)>,
    member_delay: Option<u64>,
}

impl Full {
    fn read(world: &World, at: Cell) -> Self {
        Self {
            data: world.grid.capture(at),
            entity: world.entities.peek(at).cloned(),
            spout: world.ticks.spout(at),
            member_delay: None,
        }
    }

    fn record(&self, at: Cell) -> Value {
        let data = &self.data;
        let mut record = json!({"material":data.block,"authored":data.authored});
        if let Some(s) = data.shape {
            record["shape"] = json!(if s == crate::Shape::Cube {
                "force_cube".into()
            } else {
                s.name()
            });
        }
        if let Some(c) = data.saved_contents(at) {
            record["contents"] = json!(c);
        }
        if let Some(rgb) = data.color {
            record["tint"] = json!(rgb);
        }
        if let Some(id) = data.source {
            record["source_id"] = json!(id);
        }
        if let Some(delay) = self.member_delay {
            record["delay"] = json!(delay);
        }
        if let Some(pair) = self.spout {
            record["spout"] = json!(pair);
        }
        if let Some(e) = &self.entity {
            record["entity"] = json!(e);
        }
        record
    }
}

struct Delta {
    before: Full,
    after: Full,
    guard: u64,
}

impl Delta {
    fn sides(&self, forward: bool) -> (&Full, &Full) {
        if forward {
            (&self.before, &self.after)
        } else {
            (&self.after, &self.before)
        }
    }
}

struct Plan {
    id: u64,
    member: Option<member::Frame>,
    cells: BTreeMap<Cell, Delta>,
    ticks: Vec<Wake>,
    empty_pages: BTreeSet<Cell>,
    tiles: BTreeSet<Cell>,
    mesh: BTreeMap<Cell, u8>,
    bounds: Option<(Cell, Cell)>,
    next_part: u64,
    next_source: u64,
}

impl Plan {
    fn new(world: &World) -> Self {
        Self {
            id: 0,
            member: None,
            cells: BTreeMap::new(),
            ticks: Vec::new(),
            empty_pages: BTreeSet::new(),
            tiles: BTreeSet::new(),
            mesh: BTreeMap::new(),
            bounds: None,
            next_part: world.grid.next_part_id(),
            next_source: world.grid.next_source_id(),
        }
    }

    fn finish(&mut self, world: &World) -> Result<(), Failure> {
        let (min, max) = world.grid.section_bounds();
        for &cell in self.cells.keys() {
            crate::Grid::mesh_tiles(cell, |page, bit| {
                if (0..3).all(|a| (min[a]..max[a]).contains(&page[a])) {
                    *self.mesh.entry(page).or_default() |= bit;
                }
            });
            let page = cell.map(|v| v.div_euclid(SECTION));
            if world.grid.section(page).is_none() {
                self.empty_pages.insert(page);
            }
            let (lo, hi) = self.bounds.get_or_insert((cell, cell));
            for i in 0..3 {
                lo[i] = lo[i].min(cell[i]);
                hi[i] = hi[i].max(cell[i]);
                if hi[i].abs_diff(lo[i]) >= 256 {
                    return Err(Failure::large());
                }
            }
            self.tiles.insert(cell.map(|v| v.div_euclid(TILE)));
            if self.tiles.len() > MAX_TILES {
                return Err(Failure::large());
            }
        }
        if self
            .mesh
            .values()
            .map(|v| v.count_ones() as usize)
            .sum::<usize>()
            > MAX_TILES
        {
            return Err(Failure::large());
        }
        if world.settings.ticks {
            let changed = self.cells.keys().copied().collect();
            self.ticks = world
                .ticks
                .plan(&world.tick_rules, &world.grid, &changed, |at| {
                    if let Some(change) = self.cells.get(&at) {
                        let data = &change.after.data;
                        return Some(Sample {
                            block: data.block,
                            carved: data.contents.is_some(),
                            pool: data
                                .contents
                                .as_ref()
                                .and_then(|c| c.water)
                                .map(|w| w.family),
                        });
                    }
                    let grid = &world.grid;
                    if !grid.contains(at) || !grid.resident_at(at) {
                        return None;
                    }
                    let contents = grid.contents(at);
                    Some(Sample {
                        block: grid.get(at),
                        carved: contents.is_some(),
                        pool: contents.and_then(|c| c.water).map(|w| w.family),
                    })
                });
        }
        Ok(())
    }

    fn check(&self, world: &World, forward: bool) -> Result<(), Failure> {
        let grid = &world.grid;
        let mut entities = world.entities.len();
        let mut edits = grid.override_len();
        let mut carvings = grid.carved_cells();
        for (&cell, change) in &self.cells {
            if !grid.resident_at(cell) {
                return Err(Failure::unloaded(cell));
            }
            let (from, to) = change.sides(forward);
            if grid.tracked_change(cell) != change.guard
                || Full::read(world, cell) != *from
                || to.spout.is_some_and(|(_, until)| world.ticks.now > until)
            {
                return Err(Failure::stale(cell));
            }
            entities =
                entities - usize::from(from.entity.is_some()) + usize::from(to.entity.is_some());
            edits = edits - usize::from(from.data.authored) + usize::from(to.data.authored);
            carvings = carvings - usize::from(from.data.contents.is_some())
                + usize::from(to.data.contents.is_some());
        }
        if entities > crate::entities::MAX_ENTITIES || edits > 4_194_304 || carvings > 1_048_576 {
            return Err(Failure::invalid(
                "World capacity reached: remove other edits first",
            ));
        }
        if world.settings.streamed {
            let queued = world.partial.values().map(|t| t.count_ones()).sum::<u32>();
            let additional = self
                .mesh
                .iter()
                .filter(|(p, _)| world.visible.contains(*p))
                .map(|(p, &bits)| {
                    let prior = if world.pending.contains(p) {
                        world
                            .partial
                            .get(p)
                            .copied()
                            .unwrap_or(crate::grid::ALL_TILES)
                    } else {
                        0
                    };
                    (bits & !prior).count_ones()
                })
                .sum::<u32>();
            if additional > 0 && queued + additional > MAX_PENDING_TILES {
                return Err(Failure::busy());
            }
        }
        Ok(())
    }
}

impl Plan {
    fn write(world: &mut World, cell: Cell, from: &Full, to: &Full, history: bool) {
        if history {
            world.grid.install(cell, &to.data);
        } else {
            world.grid.replace_payload(cell, &to.data);
        }
        world.ticks.set_spout(cell, to.spout);
        if let Some(journal) = &mut world.sync.journal {
            journal.push([cell[0], cell[1], cell[2], i32::from(to.data.block)]);
        }
        if from.entity != to.entity {
            world.entities.take_at(cell);
            if let Some(e) = &to.entity {
                world.entities.put_at(cell, e.clone());
            }
        }
    }

    fn apply(&mut self, world: &mut World, mode: &str) -> Result<Value, Failure> {
        if self.member.is_some() {
            return self.apply_member(world, mode);
        }
        let forward = mode != "undo";
        self.check(world, forward)?;
        let mut ticks = Vec::new();
        for w in &self.ticks {
            let (before, after) = if forward {
                (w.before, w.after)
            } else {
                (w.after, w.before)
            };
            if world.ticks.due_at(w.cell) != before {
                if self.cells.contains_key(&w.cell) {
                    return Err(Failure::stale(w.cell));
                }
                continue;
            }
            let after = after.map(|t| t.max(world.ticks.now.saturating_add(1)));
            ticks.push(Wake {
                cell: w.cell,
                before,
                after,
            });
        }
        if !world.ticks.can_install(&ticks) {
            return Err(Failure::busy());
        }
        let start = world.grid.revision();
        let mut changes = Vec::with_capacity(self.cells.len());
        for (&cell, change) in &self.cells {
            let (from, to) = change.sides(forward);
            changes.push(json!({"cell":cell,"before":from.record(cell),"after":to.record(cell)}));
            Self::write(world, cell, from, to, true);
        }
        if !forward {
            for &page in &self.empty_pages {
                world.grid.trim_empty(page);
            }
        }
        world.grid.reserved_ids(self.next_part, self.next_source);
        world.ticks.install(&ticks);
        let schedule = ticks
            .iter()
            .map(|w| json!([w.cell, w.before, w.after]))
            .collect::<Vec<_>>();
        self.ticks = ticks
            .into_iter()
            .map(|mut t| {
                if !forward {
                    std::mem::swap(&mut t.before, &mut t.after);
                }
                t
            })
            .collect();
        let mut effects = if world.settings.streamed {
            world.collect_dirty();
            Vec::new()
        } else {
            world.flush()
        };
        let revision = world.grid.revision();
        effects.push(json!({"effect":"event","name":"voxel_edit","args":[self.id,mode,revision,changes.len()]}));
        Ok(
            json!({"status":"accepted","edit":self.id,"direction":mode,"changed":changes.len(),
            "before_revision":start,"revision":revision,"generation":world.lod_generation,
            "bounds":self.bounds,"tiles":self.tiles,"changes":changes,"ticks":schedule,
            "effects":effects}),
        )
    }
}

#[derive(Default)]
pub(super) struct History {
    /// The last accepted terrain publication lives only for this generation.
    pub material: Option<Box<crate::material::TerrainPublication>>,
    serial: u64,
    undo: VecDeque<Plan>,
    redo: Vec<Plan>,
    pub last: Value,
    attempts: VecDeque<(String, Value)>,
}

impl History {
    pub(super) fn details(&self, args: &Value) -> Value {
        let back = args.get("back").map_or(Some(0.), Value::as_f64);
        if let Some(back) = back
            && (0.0..RECENT_ATTEMPTS as f64).contains(&back)
            && back.fract() == 0.
        {
            if let Some(actor) = args["actor"].as_str() {
                if let Some((_, receipt)) = self
                    .attempts
                    .iter()
                    .filter(|(id, _)| id == actor)
                    .nth(back as usize)
                {
                    return receipt.clone();
                }
            } else if back == 0. && args.get("actor").is_none() {
                return crate::pick::details::edit(&self.last);
            }
        }
        crate::pick::details::edit(&Value::Null)
    }

    fn remember(&mut self, actor: Option<String>) {
        let Some(actor) = actor else { return };
        if self.attempts.len() == RECENT_ATTEMPTS {
            self.attempts.pop_back();
        }
        self.attempts
            .push_front((actor, crate::pick::details::edit(&self.last)));
    }

    /// Only our own consecutive writes can advance earlier undo guards.
    fn advance(&mut self, result: &Value) {
        let Some(id) = result["assembly"].as_u64() else {
            return;
        };
        for frame in self
            .undo
            .iter_mut()
            .chain(&mut self.redo)
            .filter_map(|p| p.member.as_mut())
        {
            if frame.id == id
                && Some(frame.incarnation) == result["version"]["incarnation"].as_u64()
                && Some(frame.revision) == result["before_revision"].as_u64()
            {
                frame.revision += 1;
            }
        }
    }

    fn record(&mut self, world: &mut World, mut plan: Plan) -> Result<Value, Failure> {
        if plan.cells.is_empty() {
            return Ok(json!({"status":"no_change","changed":0}));
        }
        plan.id = self.serial + 1;
        let result = plan.apply(world, "apply")?;
        self.advance(&result);
        self.serial = plan.id;
        self.undo.push_back(plan);
        let mut cells: usize = self.undo.iter().map(|p| p.cells.len()).sum();
        let mut trim = !self.redo.is_empty();
        self.redo.clear();
        while self.undo.len() > HISTORY_STEPS || cells > HISTORY_CELLS {
            cells -= self.undo.pop_front().unwrap().cells.len();
            trim = true;
        }
        if trim {
            world.grid.retain_watches(
                &self
                    .undo
                    .iter()
                    .filter(|p| p.member.is_none())
                    .flat_map(|p| p.cells.keys().copied())
                    .collect(),
            );
        }
        Ok(result)
    }

    fn replay(&mut self, world: &mut World, args: &Value) -> Result<Value, Failure> {
        let redo = match args["direction"].as_str() {
            Some("undo") => false,
            Some("redo") => true,
            _ => return Err(Failure::invalid("Unknown direction: choose undo or redo")),
        };
        let Some(plan) = (if redo {
            self.redo.last_mut()
        } else {
            self.undo.back_mut()
        }) else {
            return Ok(json!({"status":"no_change","changed":0}));
        };
        if !args["edit"].is_null() && args["edit"].as_u64() != Some(plan.id) {
            return Err(Failure {
                status: "stale",
                cell: None,
                reason: "A different edit is next: check the current history".into(),
            });
        }
        let answer = plan.apply(world, if redo { "redo" } else { "undo" })?;
        self.advance(&answer);
        if redo {
            self.undo.push_back(self.redo.pop().unwrap());
        } else {
            self.redo.push(self.undo.pop_back().unwrap());
        }
        Ok(answer)
    }

    fn perform(
        &mut self,
        world: &mut World,
        op: &str,
        args: Value,
        check: impl FnMut(&Value) -> Option<Value>,
    ) -> Result<Value, Failure> {
        world.can_edit()?;
        if op == "edit_history" {
            return self.replay(world, &args);
        }
        let ruled = op == "surface_edit" && args.get("rule").is_some();
        let (owner, commands) = if matches!(op, "surface_edit" | "member_edit") {
            request::surface(world, op == "member_edit", &args, check)?
        } else {
            request::batch(world, args)?
        };
        let required = commands.len();
        let plan = plan::prepare(world, owner, commands)?;
        if ruled && plan.cells.len() != required {
            return Err(Failure::invalid(
                "Rule would leave a cell unchanged: pick a different surface",
            ));
        }
        self.record(world, plan)
    }
}

impl World {
    fn can_edit(&self) -> Result<(), Failure> {
        if self.surface != Surface::Cubes {
            return Err(Failure::invalid(
                "Smooth terrain: choose cubic cells for this edit",
            ));
        }
        if self.sync.replica.is_some() {
            return Err(Failure::invalid(
                "This copy follows a host: submit the edit to the host",
            ));
        }
        Ok(())
    }

    pub(super) fn transact(
        &mut self,
        op: &str,
        args: Value,
        check: impl FnMut(&Value) -> Option<Value>,
    ) -> Value {
        self.with_history(script_actor(&args), |history, world| {
            history.perform(world, op, args, check)
        })
    }

    fn with_history(
        &mut self,
        actor: Option<String>,
        run: impl FnOnce(&mut History, &mut Self) -> Result<Value, Failure>,
    ) -> Value {
        let mut history = std::mem::take(&mut self.history);
        let mut result = run(&mut history, self).unwrap_or_else(Failure::report);
        if result["revision"].is_null() {
            result["revision"] = json!(self.grid.revision());
        } else if result["space"] == "assembly" {
            result["world_revision"] = json!(self.grid.revision());
        }
        result["generation"] = json!(self.lod_generation);
        result["undo"] = json!(history.undo.back().map(|plan| plan.id));
        result["redo"] = json!(history.redo.last().map(|plan| plan.id));
        history.last = Value::Object(
            result
                .as_object()
                .unwrap()
                .iter()
                .filter(|(k, _)| !matches!(k.as_str(), "effects" | "changes" | "ticks"))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        );
        history.remember(actor);
        self.history = history;
        result
    }
}

fn script_actor(args: &Value) -> Option<String> {
    args["actor"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 256)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests;
