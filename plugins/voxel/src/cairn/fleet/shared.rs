// Host physics runs once. Guests rebuild only bodies whose local cells changed.
use super::super::room::{History, Pose as Player, Ships};
use super::*;
type Cells = BTreeMap<[i32; 3], u16>;

#[derive(Default)]
pub(in crate::cairn) struct Shapes(BTreeMap<u64, (u64, Cells)>);

fn contents(s: &Ship) -> Cells {
    s.grid
        .solid_cells()
        .into_iter()
        .map(|(p, b)| ([0, 1, 2].map(|k| p[k] - s.offset[k]), b))
        .collect()
}

impl Fleet {
    pub(in crate::cairn) fn changes(&self, w: &World, known: &mut Shapes, log: &mut History) {
        known.0.retain(|&id, _| {
            if w.assemblies.contains_key(&id) {
                true
            } else {
                log.retire(id as i32);
                false
            }
        });
        for (i, s) in self.ships.iter().enumerate() {
            let revision = w.assemblies[&s.id].shape_revision;
            if known.0.get(&s.id).is_some_and(|(r, _)| *r == revision) {
                continue;
            }
            let current = contents(s);
            let (_, last) = known.0.entry(s.id).or_insert_with(|| {
                let stock = if i < 3 {
                    vessel([12, 13, 23][i]).solid_cells().into_iter().collect()
                } else {
                    Cells::new()
                };
                (0, stock)
            });
            for (&[x, y, z], &b) in &current {
                if last.get(&[x, y, z]) != Some(&b) {
                    log.set([s.id as i32, x, y, z, b as i32]);
                }
            }
            for &[x, y, z] in last.keys() {
                if !current.contains_key(&[x, y, z]) {
                    log.set([s.id as i32, x, y, z, 0]);
                }
            }
            known.0.insert(s.id, (revision, current));
        }
    }
    pub(in crate::cairn) fn patch(
        &mut self,
        w: &mut World,
        frames: &Ships,
        changes: BTreeMap<u64, Cells>,
    ) {
        for i in (3..self.ships.len()).rev() {
            let id = self.ships[i].id;
            if !frames.iter().any(|f| f.0 == id) {
                self.ships.remove(i);
                w.assemblies.remove(&id);
                self.effects
                    .push(crate::json!({"effect":"remove_mesh","name":crate::assembly::name(id)}));
            }
        }
        for (id, patch) in changes {
            let Some((_, position)) = frames.iter().find(|f| f.0 == id) else {
                continue;
            };
            let index = self.ships.iter().position(|s| s.id == id);
            let mut cells = index.map(|i| contents(&self.ships[i])).unwrap_or_default();
            for (p, b) in patch {
                if b == 0 {
                    cells.remove(&p);
                } else {
                    cells.insert(p, b);
                }
            }
            if cells.is_empty() || cells.len() > 4096 {
                continue;
            }
            let low = [0, 1, 2].map(|k| cells.keys().map(|p| p[k]).min().unwrap());
            let size = [0, 1, 2].map(|k| cells.keys().map(|p| p[k] - low[k] + 1).max().unwrap());
            if size.iter().any(|&n| n > 128) {
                continue;
            }
            let mut grid = Grid::new(size);
            for (p, b) in cells {
                grid.set([0, 1, 2].map(|k| p[k] - low[k]), b);
            }
            let mut a = w.assemblies[&self.ships[index.unwrap_or(0)].id].clone();
            a.id = id;
            if index.is_none() {
                a.label = pieces::LABEL.into();
            }
            a.grid = grid.snapshot();
            a.pivot = [0, 1, 2].map(|k| PIVOT[k] - low[k] as f32);
            a.shape_revision += 1;
            a.position = [0, 1, 2].map(|k| (position[k] - self.shift[k] as f64) as f32);
            a.rotation = [3, 4, 5, 6].map(|k| position[k] as f32);
            a.moved = true;
            if let Ok(batch) = Self::prepare(w, vec![a]) {
                self.publish(w, batch, index);
            }
        }
    }
    pub(in crate::cairn) fn body(&self, index: usize, cell: [i32; 3]) -> (u64, u16) {
        let s = &self.ships[index];
        (s.id, s.block_at(cell))
    }
    pub(in crate::cairn) fn edit_remote(
        &mut self,
        w: &mut World,
        id: u64,
        cell: [i32; 3],
        before: u16,
        item: u16,
        player: Player,
        others: &[Option<Player>; 4],
    ) -> bool {
        let Some(i) = self.ships.iter().position(|s| s.id == id) else {
            return false;
        };
        let s = &self.ships[i];
        let at = s.pose.world(cell.map(|n| n as f32 + 0.5));
        let local = |p: Player| [0, 1, 2].map(|k| (p[k] - self.shift[k] as f64) as f32);
        if item > 27
            || item == before
            || s.block_at(cell) != before
            || V::from(at).distance(V::from(local(player))) > 12.
        {
            return false;
        }
        if item != 0
            && (before != 0
                || others
                    .iter()
                    .flatten()
                    .any(|p| self.fit(w, i, cell, local(*p), p[5] as f32).is_none()))
        {
            return false;
        }
        self.edit(w, i, cell, item) == Ok(true)
    }

    pub(in crate::cairn) fn occupied(&self, i: usize) -> bool {
        self.remote[i].is_some()
    }
    pub(in crate::cairn) fn release(&mut self, seat: usize) {
        for r in &mut self.remote {
            if r.is_some_and(|v| v.0 == seat) {
                *r = None;
            }
        }
    }
    pub(in crate::cairn) fn steer(
        &mut self,
        slot: &mut super::super::Slot,
        seat: usize,
        ship: u8,
        p: Player,
        wish: [f32; 3],
        fast: bool,
    ) -> bool {
        let Some(i) = ship
            .checked_sub(1)
            .map(usize::from)
            .filter(|&i| i < 3 && i < self.ships.len())
        else {
            return false;
        };
        let at = [0, 1, 2].map(|k| (p[k] - slot.shift[k] as f64) as f32);
        let s = &self.ships[i];
        if self.pilot == Some(i)
            || self.remote[i].is_some_and(|r| r.0 != seat)
            || !s.lift
            || s.block_at([7, 7, 22]) != 0
            || s.block_at([7, 8, 22]) != 0
            || (self.remote[i].is_none() && self.aboard(at) != Some(i))
        {
            return false;
        }
        slot.moorings[i] = Some(s.pose.mooring(slot.shift));
        self.remote[i] = Some((seat, wish, fast));
        true
    }
}
