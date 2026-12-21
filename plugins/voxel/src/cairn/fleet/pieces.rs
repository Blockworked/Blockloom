//! A cut transfers each face-connected island into exactly one local grid.
use super::*;
use crate::cairn::BODY_LIMIT;
use std::collections::BTreeSet;

pub(super) const LABEL: &str = "Fallen section";
type Cell = [i32; 3];
type Part = Vec<Cell>;
const FULL: &str = "Too many loose sections. Mine a fallen section first.";
const LARGE: &str = "Section too large. Cut it into smaller pieces first.";

// Cairnlight authors the starting structures with fill commands. Saves also
// store their blocks as overrides, alongside actual player additions.
pub(super) fn landmarks(w: &World) -> BTreeMap<Cell, u16> {
    let mut blocks = BTreeMap::new();
    for edit in &w.settings.edits {
        let mut words = edit.split_whitespace();
        if words.next() != Some("fill") {
            continue;
        }
        let coords: Vec<i32> = words
            .by_ref()
            .take(6)
            .filter_map(|v| v.parse().ok())
            .collect();
        let [x, y, z, u, v, r] = coords[..] else {
            continue;
        };
        let Some(name) = words.next() else {
            continue;
        };
        let Ok(id) = w.material_id(&crate::json!(name)) else {
            continue;
        };
        let volume = [x.abs_diff(u), y.abs_diff(v), z.abs_diff(r)]
            .into_iter()
            .fold(1u64, |n, d| n.saturating_mul(d as u64 + 1));
        if !contact::solid(id) || volume > 262144 {
            continue;
        }
        for a in x.min(u)..=x.max(u) {
            for b in y.min(v)..=y.max(v) {
                for c in z.min(r)..=z.max(r) {
                    if w.grid.edited_block([a, b, c]) == Some(id) {
                        blocks.insert([a, b, c], id);
                    }
                }
            }
        }
    }
    blocks
}

pub(super) fn neighbours(p: Cell) -> impl Iterator<Item = Cell> {
    (0..6).map(move |i| {
        let mut q = p;
        q[i / 2] += if i % 2 == 0 { 1 } else { -1 };
        q
    })
}

impl Ship {
    pub(super) fn restore(w: &World, a: &Assembly) -> Result<Self, Error> {
        let pose = Pose {
            position: a.position,
            q: Q::from_array(a.rotation),
        };
        let mut ship = Ship {
            id: a.id,
            grid: a.restore(w)?,
            offset: offset(a),
            drive: flight::Drive {
                velocity: a.velocity,
                spin: a.angular_velocity,
            },
            blocks: vec![],
            lift: false,
            radius: 0.,
            low: 0.,
            high: 0.,
            previous: pose,
            pose,
        };
        ship.refresh();
        Ok(ship)
    }
}

fn groups(grid: &Grid) -> Vec<Part> {
    let mut remaining: BTreeSet<_> = grid.solid_cells().into_iter().map(|(p, _)| p).collect();
    let mut out = vec![];
    while let Some(first) = remaining.pop_first() {
        let mut cells = vec![first];
        let mut i = 0;
        while i < cells.len() {
            for p in neighbours(cells[i]) {
                if remaining.remove(&p) {
                    cells.push(p);
                }
            }
            i += 1;
        }
        out.push(cells);
    }
    out
}

fn loose(
    id: u64,
    cells: &[Cell],
    get: impl Fn(Cell) -> u16,
    pose: Pose,
    drive: flight::Drive,
) -> Result<Assembly, &'static str> {
    let lo = [0, 1, 2].map(|k| cells.iter().map(|p| p[k]).min().unwrap());
    let size = [0, 1, 2].map(|k| cells.iter().map(|p| p[k] - lo[k] + 1).max().unwrap());
    if size.iter().any(|&s| s > 128) {
        return Err(LARGE);
    }
    let mut grid = Grid::new(size);
    for &p in cells {
        grid.set([0, 1, 2].map(|k| p[k] - lo[k]), get(p));
    }
    let pivot = [0, 1, 2].map(|k| (size[k] / 2) as f32 + PIVOT[k].fract());
    let position = pose.world([0, 1, 2].map(|k| lo[k] as f32 + pivot[k]));
    let velocity = V::from(drive.velocity)
        + V::from(drive.spin).cross(V::from(position) - V::from(pose.position));
    Ok(Assembly {
        id,
        label: LABEL.into(),
        grid: grid.snapshot(),
        position,
        rotation: pose.q.to_array(),
        velocity: velocity.to_array(),
        angular_velocity: drive.spin,
        pivot,
        entities: vec![],
        ticks: vec![],
        authority: Authority::Kinematic,
        incarnation: 1,
        shape_revision: 1,
        sockets: vec![],
        seats: vec![],
        moved: false,
        solver_tick: 0,
    })
}

fn partition(
    w: &World,
    a: &Assembly,
    mut next: u64,
    room: usize,
) -> Result<Vec<Assembly>, &'static str> {
    let mut grid = a
        .restore(w)
        .map_err(|_| "Cannot read assembly. Reload the world.")?;
    let mut parts = groups(&grid);
    if parts.len() < 2 {
        return Ok(vec![]);
    }
    if parts.len() - 1 > room {
        return Err(FULL);
    }
    if !a.entities.is_empty() || !a.ticks.is_empty() || !a.sockets.is_empty() || !a.seats.is_empty()
    {
        return Err("This section has attached components. Remove them first.");
    }
    let helm = [0, 1, 2].map(|k| [7, 6, 22][k] + offset(a)[k]);
    let root = parts
        .iter()
        .position(|p| a.label != LABEL && p.contains(&helm))
        .unwrap_or_else(|| {
            parts
                .iter()
                .enumerate()
                .max_by_key(|(_, p)| p.len())
                .unwrap()
                .0
        });
    parts.swap_remove(root);
    let mut output = vec![a.clone()];
    // Translate the parent's grown-grid coordinates back into its stable frame.
    let parent = Pose {
        position: a.position,
        q: Q::from_array(a.rotation),
    };
    let drive = flight::Drive {
        velocity: a.velocity,
        spin: a.angular_velocity,
    };
    let off = offset(a);
    for cells in parts {
        let local: Vec<_> = cells
            .iter()
            .map(|p| [0, 1, 2].map(|k| p[k] - off[k]))
            .collect();
        output.push(loose(
            next,
            &local,
            |p| grid.get([0, 1, 2].map(|k| p[k] + off[k])),
            parent,
            drive,
        )?);
        next += 1;
        for cell in cells {
            grid.set(cell, 0);
        }
    }
    output[0].grid = grid.snapshot();
    Ok(output)
}

pub(super) fn split_legacy(
    w: &World,
    ships: &mut Vec<Ship>,
    saved: &mut BTreeMap<u64, Assembly>,
) -> Result<(), Error> {
    for i in 0..ships.len() {
        let id = ships[i].id;
        let a = &saved[&id];
        let next = saved.keys().next_back().copied().unwrap_or(0) + 1;
        let split =
            partition(w, a, next, BODY_LIMIT.saturating_sub(saved.len())).map_err(Error::new)?;
        for piece in split {
            let ship = Ship::restore(w, &piece)?;
            if piece.id == id {
                ships[i] = ship;
            } else {
                ships.push(ship);
            }
            saved.insert(piece.id, piece);
        }
    }
    Ok(())
}

impl Fleet {
    pub(super) fn prepare(
        w: &World,
        parts: Vec<Assembly>,
    ) -> Result<Vec<(Assembly, Ship, Value)>, &'static str> {
        parts
            .into_iter()
            .map(|a| {
                let mesh = a
                    .mesh(w)
                    .map_err(|_| "Cannot build this section. Try a smaller piece.")?;
                let ship =
                    Ship::restore(w, &a).map_err(|_| "Invalid assembly. Reload the world.")?;
                Ok((a, ship, mesh))
            })
            .collect()
    }
    pub(super) fn publish(
        &mut self,
        w: &mut World,
        parts: Vec<(Assembly, Ship, Value)>,
        replace: Option<usize>,
    ) {
        for (a, mut ship, mesh) in parts {
            w.next_assembly = w.next_assembly.max(a.id + 1);
            w.assemblies.insert(a.id, a);
            self.effects.push(mesh);
            if let Some(i) = replace
                && ship.id == self.ships[i].id
            {
                ship.previous = self.ships[i].previous;
                self.ships[i] = ship;
            } else {
                self.ships.push(ship);
            }
        }
    }
    // Stage the whole crater before publishing any mesh or changing a collider.
    pub(super) fn break_cells(
        &mut self,
        w: &mut World,
        i: usize,
        cells: &[Cell],
    ) -> Result<(), &'static str> {
        let s = &self.ships[i];
        let id = s.id;
        let mut a = w.assemblies[&id].clone();
        if !a.entities.is_empty()
            || !a.ticks.is_empty()
            || !a.sockets.is_empty()
            || !a.seats.is_empty()
            || w.joints.values().any(|j| j.a == id || j.b == id)
        {
            return Err("Attached components prevent this break. Detach them first.");
        }
        let mut grid = a
            .restore(w)
            .map_err(|_| "Cannot read assembly. Reload the world.")?;
        for p in cells {
            grid.set([0, 1, 2].map(|k| p[k] + s.offset[k]), 0);
        }
        if grid.solid_count() == 0 {
            if i < NAMES.len() {
                return Err("The helm must remain. Repair the hull.");
            }
            w.assemblies.remove(&id);
            self.ships.remove(i);
            self.effects
                .push(crate::json!({"effect":"remove_mesh","name":crate::assembly::name(id)}));
        } else {
            a.grid = grid.snapshot();
            a.shape_revision = a.shape_revision.wrapping_add(1).max(1);
            let mut parts = partition(
                w,
                &a,
                w.next_assembly,
                BODY_LIMIT.saturating_sub(w.assemblies.len()),
            )?;
            if parts.is_empty() {
                parts.push(a);
            }
            let batch = Self::prepare(w, parts)?;
            self.publish(w, batch, Some(i));
            if self.pilot == Some(i) && !self.ships[i].lift {
                self.pilot = None;
            }
        }
        self.solver.invalidate(id);
        Ok(())
    }

    pub(super) fn edit_piece(
        &mut self,
        w: &mut World,
        i: usize,
        p: Cell,
        block: u16,
    ) -> Result<bool, &'static str> {
        let s = &self.ships[i];
        let id = s.id;
        let cell = [0, 1, 2].map(|k| p[k] + s.offset[k]);
        let old = w.assemblies[&id].clone();
        let mut result = crate::assembly::set(w, id, cell, block, None)
            .map_err(|_| "Ship edit refused. Free some space on the hull.")?;
        if result["changed"] != 1 {
            return Ok(false);
        }
        if let Some(a) = w.assemblies.get(&id) {
            let prepared = (|| {
                let parts = partition(
                    w,
                    a,
                    w.next_assembly,
                    BODY_LIMIT.saturating_sub(w.assemblies.len()),
                )?;
                if parts.is_empty() {
                    let ship =
                        Ship::restore(w, a).map_err(|_| "Cannot read ship. Reload the world.")?;
                    let mesh = result["effects"]
                        .as_array_mut()
                        .and_then(Vec::pop)
                        .ok_or("Missing assembly mesh. Reload the world.")?;
                    return Ok(vec![(a.clone(), ship, mesh)]);
                }
                Self::prepare(w, parts)
            })();
            match prepared {
                Ok(batch) => self.publish(w, batch, Some(i)),
                Err(e) => {
                    w.assemblies.insert(id, old);
                    return Err(e);
                }
            }
        } else {
            self.ships.remove(i);
            if let Some(effects) = result["effects"].as_array_mut() {
                self.effects.append(effects);
            }
        }
        if self.pilot == Some(i) && !self.ships[i].lift {
            self.pilot = None;
        }
        self.solver.invalidate(id);
        Ok(true)
    }

    pub(in crate::cairn) fn dig(
        &mut self,
        w: &mut World,
        cell: Cell,
    ) -> Result<bool, &'static str> {
        self.detach(w, Some(cell), neighbours(cell))
    }

    pub(super) fn settle_saved(&mut self, w: &mut World) {
        let seeds: Vec<_> = w
            .grid
            .edited_cells()
            .filter(|(_, b)| contact::solid(*b))
            .map(|(p, _)| p)
            .collect();
        // A large legacy build can stay static if conversion would exceed a save limit.
        let _ = self.detach(w, None, seeds);
    }

    // Only authored additions can detach from the world. Generated islands are anchors.
    fn detach(
        &mut self,
        w: &mut World,
        cut: Option<Cell>,
        seeds: impl IntoIterator<Item = Cell>,
    ) -> Result<bool, &'static str> {
        let mut seen = BTreeSet::new();
        let mut supported = BTreeSet::new();
        let mut parts = vec![];
        for seed in seeds {
            if seen.contains(&seed) || !w.grid.edited_block(seed).is_some_and(contact::solid) {
                continue;
            }
            let mut queue = vec![seed];
            seen.insert(seed);
            let mut anchored = false;
            let mut i = 0;
            while i < queue.len() {
                let p = queue[i];
                if p[1] <= 0
                    || w.entities.contains_key(&p)
                    || self
                        .landmarks
                        .get(&p)
                        .is_some_and(|&id| id == w.grid.get(p))
                {
                    anchored = true;
                    break;
                }
                for n in neighbours(p) {
                    if Some(n) == cut {
                        continue;
                    }
                    if supported.contains(&n) {
                        anchored = true;
                        break;
                    }
                    if seen.contains(&n) || !contact::solid(w.grid.get(n)) {
                        continue;
                    }
                    if w.grid.edited_block(n).is_none() {
                        anchored = true;
                        break;
                    }
                    seen.insert(n);
                    queue.push(n);
                }
                if anchored || queue.len() > w.settings.max_fragment_cells {
                    anchored = true;
                    break;
                }
                i += 1;
            }
            if anchored {
                supported.extend(queue);
                continue;
            }
            if w.assemblies.len() + parts.len() >= BODY_LIMIT {
                if cut.is_none() {
                    break;
                }
                return Err(FULL);
            }
            let pose = Pose {
                position: [0, 1, 2].map(|k| PIVOT[k] + w.origin[k] + (seed[k] - w.shift[k]) as f32),
                q: Q::IDENTITY,
            };
            let local: Vec<_> = queue
                .iter()
                .map(|p| [0, 1, 2].map(|k| p[k] - seed[k]))
                .collect();
            let result = loose(
                w.next_assembly + parts.len() as u64,
                &local,
                |p| w.grid.get([0, 1, 2].map(|k| p[k] + seed[k])),
                pose,
                Default::default(),
            );
            if result.is_err() && cut.is_none() {
                continue;
            }
            parts.push((result?, queue));
        }
        let (bodies, cells): (Vec<_>, Vec<_>) = parts.into_iter().unzip();
        let prepared = Self::prepare(w, bodies)?;
        if let Some(cell) = cut {
            if !w.grid.set(cell, 0) {
                return Ok(false);
            }
            self.landmarks.remove(&cell);
            w.touch(cell, cell);
        }
        for cells in cells {
            for p in cells {
                w.grid.set(p, 0);
                w.touch(p, p);
            }
        }
        self.publish(w, prepared, None);
        Ok(true)
    }
}
