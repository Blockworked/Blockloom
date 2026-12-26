//! A member edit uses the local frame at admission. The body can move during undo.

use super::{BTreeMap, Cell, Failure, Full, Payload, Plan, Value, World, json};
use crate::{Grid, assembly::Assembly};

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub(super) id: u64,
    pub(super) incarnation: u64,
    pub(super) revision: u64,
    old: Cell,
    new: Cell,
    shift: Cell,
    pivot: [f32; 3],
}

impl Frame {
    pub(super) fn new(member: &Assembly) -> Self {
        Self {
            id: member.id,
            incarnation: member.incarnation,
            revision: member.shape_revision,
            old: member.grid.size,
            new: member.grid.size,
            shift: [0; 3],
            pivot: member.pivot,
        }
    }

    fn stage(&mut self, cell: Cell) -> Result<(), Failure> {
        for a in 0..3 {
            let end = self.new[a] - self.shift[a];
            self.shift[a] = self.shift[a].max(-cell[a]);
            self.new[a] = end.max(cell[a] + 1) + self.shift[a];
            if self.new[a] > 128 {
                return Err(Failure::at(
                    "outside",
                    cell,
                    "Assembly would span over 128 cells: build closer",
                ));
            }
        }
        Ok(())
    }
}

fn add(cell: Cell, shift: Cell) -> Cell {
    [0, 1, 2].map(|a| cell[a] + shift[a])
}

pub(super) fn read(grid: &Grid, member: &Assembly, cell: Cell) -> Result<Full, Failure> {
    if cell.iter().any(|c| !(-127..=127).contains(c)) {
        return Err(Failure::at(
            "outside",
            cell,
            "Outside assembly limits: build within 128 blocks",
        ));
    }
    if member.sockets.iter().any(|s| s.cell == cell) || member.seats.iter().any(|s| s.cell == cell)
    {
        return Err(Failure::at(
            "bearing",
            cell,
            "Cell carries a seat or socket: unload and remove it first",
        ));
    }
    let data = if grid.contains(cell) {
        grid.capture(cell)
    } else {
        Payload::whole(0)
    };
    Ok(Full {
        data,
        entity: member
            .entities
            .iter()
            .find(|(c, _)| *c == cell)
            .map(|(_, e)| e.clone()),
        member_delay: member
            .ticks
            .iter()
            .find(|(c, _)| *c == cell)
            .map(|(_, delay)| *delay),
        spout: None,
    })
}

impl Plan {
    pub(super) fn finish_member(&mut self) -> Result<(), Failure> {
        let member = self.member.as_mut().expect("member stroke");
        for &at in self.cells.keys() {
            member.stage(at)?;
            let (lo, hi) = self.bounds.get_or_insert((at, at));
            for a in 0..3 {
                lo[a] = lo[a].min(at[a]);
                hi[a] = hi[a].max(at[a]);
            }
        }
        Ok(())
    }

    pub(super) fn apply_member(&mut self, world: &mut World, mode: &str) -> Result<Value, Failure> {
        let frame = self.member.as_mut().expect("member stroke");
        let first = self.cells.first_key_value().expect("nonempty stroke").0;
        let lost = || Failure::stale(*first);
        let mut body = world.assemblies.get(&frame.id).cloned().ok_or_else(lost)?;
        let forward = mode != "undo";
        let (from_size, to_size, shift) = if forward {
            (frame.old, frame.new, frame.shift)
        } else {
            (frame.new, frame.old, frame.shift.map(|n| -n))
        };
        if body.incarnation != frame.incarnation
            || body.shape_revision != frame.revision
            || body.grid.size != from_size
        {
            return Err(lost());
        }
        let source = body
            .restore(world)
            .map_err(|e| Failure::invalid(e.to_string()))?;
        let mut target = source.local_grid(to_size);
        let mut entities: BTreeMap<_, _> = body
            .entities
            .iter()
            .map(|(cell, e)| (add(*cell, shift), e.clone()))
            .collect();
        let mut ticks: BTreeMap<_, _> = body
            .ticks
            .iter()
            .map(|(cell, t)| (add(*cell, shift), *t))
            .collect();
        let mut changes = Vec::with_capacity(self.cells.len());
        let before_at = |cell| {
            if forward {
                cell
            } else {
                add(cell, frame.shift)
            }
        };
        let after_at = |cell| {
            if forward {
                add(cell, frame.shift)
            } else {
                cell
            }
        };
        for (at, _) in source.solid_cells() {
            let next = add(at, shift);
            if !self.cells.contains_key(&if forward { at } else { next }) {
                if !target.contains(next) {
                    return Err(lost());
                }
                target.copy_local(next, &source, at);
            }
        }
        for (&cell, delta) in &self.cells {
            let (from, to) = delta.sides(forward);
            let (old, new) = (before_at(cell), after_at(cell));
            if read(&source, &body, old)? != *from {
                return Err(Failure::stale(old));
            }
            if to.data.block != 0 {
                if !target.contains(new) {
                    return Err(lost());
                }
                target.replace_payload(new, &to.data);
            }
            if let Some(e) = &to.entity {
                entities.insert(new, e.clone());
            } else {
                entities.remove(&new);
            }
            if let Some(delay) = to.member_delay {
                ticks.insert(new, delay);
            } else {
                ticks.remove(&new);
            }
            changes.push(json!({"cell":old,"result_cell":new,"before":from.record(old),"after":to.record(new)}));
        }
        if target.solid_count() == 0 {
            return Err(Failure::invalid(
                "Last assembly cell: dock before removing the entire structure",
            ));
        }
        if target.solid_count() > world.settings.max_fragment_cells as u64 {
            return Err(Failure::invalid(
                "Assembly is full: remove some cells first",
            ));
        }
        target.reserved_ids(self.next_part.max(source.next_part_id()), 1);
        body.grid = target.snapshot();
        body.entities = entities.into_iter().collect();
        body.ticks = ticks.into_iter().collect();
        body.pivot = if forward {
            [0, 1, 2].map(|a| frame.pivot[a] + frame.shift[a] as f32 * world.voxel)
        } else {
            frame.pivot
        };
        for s in &mut body.sockets {
            s.cell = add(s.cell, shift);
        }
        for s in &mut body.seats {
            s.cell = add(s.cell, shift);
        }
        let before = body.shape_revision;
        body.advance_revision()
            .map_err(|e| Failure::invalid(e.to_string()))?;
        let mesh = body
            .mesh_from(world, &target)
            .map_err(|e| Failure::invalid(e.to_string()))?;
        frame.revision = body.shape_revision;
        let version = body.version(world);
        world.assemblies.insert(body.id, body);
        let effects = vec![
            mesh,
            json!({"effect":"event","name":"voxel_edit","args":[self.id,mode,frame.revision,changes.len(),frame.id]}),
        ];
        Ok(
            json!({"status":"accepted","edit":self.id,"direction":mode,"changed":changes.len(),
            "space":"assembly","assembly":frame.id,"version":version,"before_revision":before,
            "revision":frame.revision,"bounds":self.bounds,"shift":shift,"changes":changes,"effects":effects}),
        )
    }
}
