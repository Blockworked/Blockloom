//! Moving a cell transfers ownership of its inventory and scheduled work.

use super::{BTreeMap, Cell, Delta, Full, Payload, Plan, Wake, World};
use crate::entities::BlockEntity;
use blockloom_plugin_sdk::{Error, Value, json};

pub(crate) struct Transfer {
    plan: Plan,
    delays: BTreeMap<Cell, u64>,
}

impl Transfer {
    pub(crate) fn new(world: &World) -> Self {
        Self {
            plan: Plan::new(world),
            delays: BTreeMap::new(),
        }
    }

    pub(crate) fn stage(
        &mut self,
        world: &World,
        cell: Cell,
        mut data: Payload,
        entity: Option<BlockEntity>,
        delay: Option<u64>,
    ) -> Result<(), Error> {
        if !world.grid.contains(cell)
            || !world.grid.resident_at(cell)
            || self.plan.cells.contains_key(&cell)
        {
            return Err(Error::bad_argument(format!(
                "Unavailable transfer cell {cell:?}: use distinct loaded cells"
            )));
        }
        data.authored = world.settings.streamed;
        if let Some(delay) = delay {
            self.delays
                .insert(cell, world.ticks.now.saturating_add(delay.max(1)));
        }
        self.plan.cells.insert(
            cell,
            Delta {
                before: Full::read(world, cell),
                after: Full {
                    data,
                    entity,
                    spout: None,
                    member_delay: None,
                },
                guard: world.grid.tracked_change(cell),
            },
        );
        Ok(())
    }

    /// Replace terrain and body effects together, leaving unrelated queued work alone.
    pub(crate) fn commit(mut self, world: &mut World) -> Result<Vec<Value>, Error> {
        let plan = &mut self.plan;
        plan.finish(world)
            .and_then(|_| plan.check(world, true))
            .map_err(|failure| Error::bad_argument(failure.reason))?;
        let Some((lo, hi)) = plan.bounds else {
            return Err(Error::bad_argument("Empty transfer: choose solid cells"));
        };
        if world.settings.streamed && !world.packed_terrain() {
            let cost = plan
                .mesh
                .iter()
                .filter(|(page, _)| world.visible.contains(*page))
                .map(|(page, mask)| {
                    let prior = if world.pending.contains(page) {
                        world
                            .partial
                            .get(page)
                            .copied()
                            .unwrap_or(crate::grid::ALL_TILES)
                    } else {
                        0
                    };
                    (prior | *mask).count_ones() as usize
                })
                .sum::<usize>();
            if cost > world.settings.pages_per_tick.max(1) * 8
                || (cfg!(target_arch = "wasm32") && world.settings.preset == "infinite")
            {
                return Err(Error::bad_argument(
                    "Transfer exceeds one mesh update: use a smaller loaded structure or increase pages per tick",
                ));
            }
        }
        let mut wakes = BTreeMap::new();
        for tick in plan.ticks.drain(..) {
            if tick.before.is_none() || plan.cells.contains_key(&tick.cell) {
                wakes.insert(tick.cell, tick);
            }
        }
        for (&cell, change) in &plan.cells {
            let before = world.ticks.due_at(cell);
            let after = self.delays.get(&cell).copied().or_else(|| {
                (change.after.data.block != 0)
                    .then(|| wakes.get(&cell).map_or(before, |w| w.after))
                    .flatten()
            });
            wakes.insert(
                cell,
                Wake {
                    cell,
                    before,
                    after,
                },
            );
        }
        let ticks: Vec<_> = wakes
            .into_values()
            .filter(|w| w.before != w.after)
            .collect();
        if !world.ticks.can_install(&ticks) {
            return Err(Error::bad_argument(
                "Not enough scheduled tick slots: let nearby fluids settle before moving the structure",
            ));
        }
        for (&cell, change) in &plan.cells {
            Plan::write(world, cell, &change.before, &change.after, false);
        }
        world.ticks.install(&ticks);
        let mut effects = world.flush_pages(Some(&plan.mesh));
        let point = |at: Cell| {
            [0, 1, 2].map(|a| world.origin[a] + (at[a] - world.shift[a]) as f32 * world.voxel)
        };
        effects.push(json!({"effect":"nav_dirty","min":point(lo),"max":point(hi.map(|v|v+1))}));
        Ok(effects)
    }
}
