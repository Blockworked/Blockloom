//! Validate a stroke and reduce repeated writes to their final per-cell delta.

use super::{Cell, Delta, Failure, Full, Plan, Value, World};
use crate::{
    grid::{Block, Mask, patch::Payload},
    water::Levels,
};
use serde::Deserialize;
use std::collections::BTreeSet;

const MAX_VISITS: usize = 2048;
const MAX_PART_ID: u64 = 9_007_199_254_740_991;
type Sub = [u8; 3];
type Region = [Sub; 2];

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    #[serde(skip)]
    Consume {
        cell: Cell,
        material: Value,
    },
    Set {
        cell: Cell,
        material: Value,
    },
    Remove {
        cell: Cell,
    },
    Place {
        cell: Cell,
        material: Value,
    },
    Shape {
        cell: Cell,
        shape: String,
    },
    Box {
        cell: Cell,
        end: Cell,
        material: Value,
    },
    Sphere {
        cell: Cell,
        radius: u32,
        material: Value,
    },
    Stamp {
        cell: Cell,
        blocks: Vec<(Cell, Value)>,
    },
    Chip {
        cell: Cell,
        region: Region,
    },
    Fill {
        cell: Cell,
        region: Region,
    },
    Embed {
        cell: Cell,
        region: Region,
        material: Value,
    },
    Unembed {
        cell: Cell,
        part: u64,
    },
    Source {
        cell: Cell,
        material: Value,
    },
    Drain {
        cell: Cell,
        source: Option<u64>,
    },
    Pour {
        cell: Cell,
        sub: Sub,
        material: Value,
        amount: u32,
    },
    Scoop {
        cell: Cell,
        sub: Sub,
    },
}

fn mask([lo, hi]: Region) -> Result<Mask, Failure> {
    if (0..3).any(|a| lo[a] >= hi[a] || hi[a] > 8) {
        return Err(Failure::invalid(
            "Invalid subcell box: use increasing bounds from 0 through 8",
        ));
    }
    Ok(Mask::block(lo.map(usize::from), hi.map(usize::from)))
}

fn pocket(sub: Sub) -> Result<Sub, Failure> {
    if sub.iter().any(|&c| c >= 8) {
        return Err(Failure::invalid(
            "Unknown subcell: use coordinates from 0 through 7",
        ));
    }
    Ok(sub)
}

struct Draft<'a> {
    world: &'a World,
    member: Option<(&'a crate::assembly::Assembly, crate::Grid)>,
    levels: Levels,
    plan: Plan,
    remaining: usize,
}

impl<'a> Draft<'a> {
    fn material(&self, id: &Value) -> Result<Block, Failure> {
        if id.is_null()
            || id.is_number() && !id.as_f64().is_some_and(|n| n.fract() == 0.)
            || id.as_str() == Some("")
        {
            return Err(Failure::invalid(
                "Invalid material: use a block name or a whole ID",
            ));
        }
        self.world
            .material_id(id)
            .map_err(|e| Failure::invalid(format!("{e}: choose a registered block")))
    }

    fn read(&mut self, at: Cell) -> Result<Payload, Failure> {
        self.remaining = self.remaining.checked_sub(1).ok_or_else(Failure::large)?;
        if let Some(change) = self.plan.cells.get(&at) {
            return Ok(change.after.data.clone());
        }
        let grid = &self.world.grid;
        let before = if let Some((member, local)) = &self.member {
            super::member::read(local, member, at)?
        } else {
            if !grid.contains(at) {
                return Err(Failure::at(
                    "outside",
                    at,
                    "Outside the world: move the stroke inside its bounds",
                ));
            }
            if !grid.resident_at(at) {
                return Err(Failure::unloaded(at));
            }
            Full::read(self.world, at)
        };
        if before.data.density.is_some() {
            return Err(Failure::at(
                "rejected",
                at,
                "Cell holds a density sample: use the smooth sculpting tools",
            ));
        }
        let after = before.clone();
        let data = after.data.clone();
        self.plan.cells.insert(
            at,
            Delta {
                before,
                after,
                guard: grid.tracked_change(at),
            },
        );
        Ok(data)
    }

    fn put(&mut self, at: Cell, mut data: Payload) {
        let change = self.plan.cells.get_mut(&at).expect("read first");
        let before = &change.before;
        data.authored = before.data.authored
            || (self.member.is_none()
                && self.world.settings.streamed
                && data.block != before.data.block);
        change.after.member_delay = before
            .member_delay
            .filter(|_| data.block == before.data.block);
        change.after.spout = before.spout.filter(|_| data.block == before.data.block);
        change.after.entity = before.entity.clone().filter(|e| {
            self.world
                .registry
                .get(data.block)
                .and_then(|d| d.entity.as_ref())
                .is_some_and(|d| d.kind == e.kind)
        });
        change.after.data = data;
    }

    fn set(&mut self, cell: Cell, block: Block, place: bool) -> Result<(), Failure> {
        let old = self.read(cell)?;
        if place && (old.block != 0 || block == 0) {
            return Err(Failure::at(
                "occupied",
                cell,
                "Cannot place here: choose an empty cell and a solid block",
            ));
        }
        if old.protected() {
            return Err(Failure::at(
                "rejected",
                cell,
                "Parts or water would be lost: remove them first",
            ));
        }
        if self.levels.is_fluid(old.block) || self.levels.is_fluid(block) {
            return Err(Failure::at(
                "rejected",
                cell,
                "Fluid cell: use source or drain",
            ));
        }
        if old.block != block || old.shape.is_some() {
            self.put(cell, Payload::whole(block));
        }
        Ok(())
    }

    fn carve(
        &mut self,
        cell: Cell,
        edit: impl FnOnce(&mut crate::Grid) -> Result<(), String>,
    ) -> Result<(), Failure> {
        let old = self.read(cell)?;
        if old.block == 0
            || self.levels.is_fluid(old.block)
            || self
                .world
                .registry
                .get(old.block)
                .is_some_and(|b| !b.collide)
        {
            return Err(Failure::at(
                "rejected",
                cell,
                "No colliding block: choose a solid cell",
            ));
        }
        let data = self
            .world
            .grid
            .preview_cell(&old, &mut self.plan.next_part, edit)
            .map_err(|why| {
                Failure::at(
                    "rejected",
                    cell,
                    format!("{why}: adjust the selected region"),
                )
            })?;
        self.put(cell, data);
        Ok(())
    }

    fn brush(
        &mut self,
        cell: Cell,
        end: Cell,
        block: Block,
        radius: Option<u32>,
    ) -> Result<(), Failure> {
        let lo = [0, 1, 2].map(|i| cell[i].min(end[i]));
        let hi = [0, 1, 2].map(|i| cell[i].max(end[i]));
        let count = (0..3).fold(1u64, |n, i| {
            n.saturating_mul(u64::from(hi[i].abs_diff(lo[i])) + 1)
        });
        if count > MAX_VISITS as u64 * 3 {
            return Err(Failure::large());
        }
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let at = [x, y, z];
                    if let Some(r) = radius {
                        let r = r as i32;
                        if (0..3).map(|a| (at[a] - lo[a] - r).pow(2)).sum::<i32>() > r * r {
                            continue;
                        }
                    }
                    self.set(at, block, false)?;
                }
            }
        }
        Ok(())
    }

    fn apply(&mut self, op: Op) -> Result<(), Failure> {
        const AT: Cell = [0; 3];
        if self.member.is_some() && matches!(op, Op::Source { .. } | Op::Drain { .. }) {
            return Err(Failure::invalid(
                "Open water needs terrain: use pour or scoop in a moving pocket",
            ));
        }
        match op {
            Op::Consume { cell, material } => {
                let block = self.material(&material)?;
                let old = self.read(cell)?;
                if block == 0
                    || old.block != block
                    || self.levels.is_fluid(block)
                    || old.contents.is_some()
                    || old.shape.is_some()
                    || old.color.is_some()
                    || self.plan.cells[&cell].before.entity.is_some()
                {
                    return Err(Failure::at(
                        "rejected",
                        cell,
                        "Rule input unavailable: supply the required intact block without stored data",
                    ));
                }
                self.put(cell, Payload::whole(0));
            }
            Op::Set { cell, material } => self.set(cell, self.material(&material)?, false)?,
            Op::Remove { cell } => self.set(cell, 0, false)?,
            Op::Place { cell, material } => self.set(cell, self.material(&material)?, true)?,
            Op::Box {
                cell,
                end,
                material,
            } => self.brush(cell, end, self.material(&material)?, None)?,
            Op::Sphere {
                cell,
                radius,
                material,
            } => {
                if radius > 8 {
                    return Err(Failure::large());
                }
                let (lo, hi) = (
                    cell.map(|v| v.saturating_sub(radius as i32)),
                    cell.map(|v| v.saturating_add(radius as i32)),
                );
                self.brush(lo, hi, self.material(&material)?, Some(radius))?;
            }
            Op::Stamp { cell, blocks } => {
                if blocks.is_empty() || blocks.len() > self.remaining {
                    return Err(Failure::large());
                }
                let mut seen = BTreeSet::new();
                for (offset, material) in blocks {
                    if !seen.insert(offset) {
                        return Err(Failure::invalid(
                            "Duplicate stamp offset: specify each cell once",
                        ));
                    }
                    let at = [0, 1, 2].map(|a| cell[a].saturating_add(offset[a]));
                    self.set(at, self.material(&material)?, false)?;
                }
            }
            Op::Shape { cell, shape } => {
                self.carve(cell, |g| g.reshape_named(AT, &shape).map(drop))?
            }
            Op::Chip { cell, region } => {
                let cut = mask(region)?;
                self.carve(cell, |g| g.carve(AT, cut, None).map(drop))?;
            }
            Op::Fill { cell, region } => {
                let fill = mask(region)?;
                self.carve(cell, |g| g.fill(AT, fill, None).map(drop))?;
            }
            Op::Embed {
                cell,
                region,
                material,
            } => {
                let part = self.material(&material)?;
                let extent = mask(region)?;
                if self.plan.next_part >= MAX_PART_ID {
                    return Err(Failure::invalid("Part IDs exhausted: start a new world"));
                }
                let world = self.world;
                self.carve(cell, |g| {
                    world.embed_allowed(part, g.get(AT))?;
                    g.place_part(AT, part, extent, None).map(drop)
                })?;
            }
            Op::Unembed { cell, part } => {
                self.carve(cell, |g| g.remove_part(AT, part, None).map(drop))?
            }
            Op::Source { cell, material } => {
                let block = self.material(&material)?;
                if !self.levels.source(block) {
                    return Err(Failure::invalid("Invalid source: use a level zero fluid"));
                }
                let old = self.read(cell)?;
                if old.block != 0 {
                    return Err(Failure::at(
                        "occupied",
                        cell,
                        "Source needs room: choose an empty cell",
                    ));
                }
                if self.plan.next_source >= MAX_PART_ID {
                    return Err(Failure::invalid("Source IDs exhausted: start a new world"));
                }
                let mut data = Payload::whole(block);
                data.source = Some(self.plan.next_source);
                self.plan.next_source += 1;
                self.put(cell, data);
            }
            Op::Drain { cell, source } => {
                let old = self.read(cell)?;
                if old.source != source {
                    return Err(Failure::stale(cell));
                }
                if !self.levels.source(old.block) || old.protected() {
                    return Err(Failure::at(
                        "rejected",
                        cell,
                        "No full source here: pick a level zero fluid",
                    ));
                }
                self.put(cell, Payload::whole(0));
            }
            Op::Pour {
                cell,
                sub,
                material,
                amount,
            } => {
                let sub = pocket(sub)?;
                let block = self.material(&material)?;
                let family = self
                    .levels
                    .family(block)
                    .ok_or_else(|| Failure::invalid("Unknown fluid: use a registered fluid"))?;
                if !(1..=512).contains(&amount) {
                    return Err(Failure::invalid(
                        "Invalid volume: pour from 1 to 512 subcells",
                    ));
                }
                self.carve(cell, |g| g.pour(AT, sub, family, amount, None).map(drop))?;
            }
            Op::Scoop { cell, sub } => {
                let sub = pocket(sub)?;
                self.carve(cell, |g| g.drain(AT, sub, None).map(drop))?;
            }
        }
        Ok(())
    }
}

pub(super) fn prepare(
    world: &World,
    owner: Option<u64>,
    commands: Vec<Op>,
) -> Result<Plan, Failure> {
    if commands.is_empty() || commands.len() > MAX_VISITS {
        return Err(Failure::large());
    }
    let mut plan = Plan::new(world);
    let member = if let Some(id) = owner {
        let body = world
            .assemblies
            .get(&id)
            .ok_or_else(|| Failure::invalid("Missing member: pick it again"))?;
        let grid = body
            .restore(world)
            .map_err(|e| Failure::invalid(e.to_string()))?;
        plan.next_part = grid.next_part_id();
        plan.member = Some(super::member::Frame::new(body));
        Some((body, grid))
    } else {
        None
    };
    let mut draft = Draft {
        world,
        member,
        plan,
        remaining: MAX_VISITS,
        levels: Levels::new(&world.registry),
    };
    for op in commands {
        draft.apply(op)?;
    }
    draft
        .plan
        .cells
        .retain(|_, delta| delta.before != delta.after);
    if draft.member.is_some() {
        draft.plan.finish_member()?;
    } else {
        draft.plan.finish(world)?;
    }
    Ok(draft.plan)
}
