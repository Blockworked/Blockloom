//! Hydraulic and thermal components use actual link endpoints, never visual adjacency.
use super::*;

fn root(parents: &mut [usize], mut i: usize) -> usize {
    while parents[i] != i {
        parents[i] = parents[parents[i]];
        i = parents[i];
    }
    i
}

fn components(spec: &FieldSpec, connected: impl Fn(&Link) -> bool) -> Vec<usize> {
    let mut parents: Vec<_> = (0..spec.cells.len()).collect();
    for l in spec.links.iter().filter(|l| connected(l)) {
        let a = root(&mut parents, l.from as usize);
        let b = root(&mut parents, l.to as usize);
        parents[a.max(b)] = a.min(b);
    }
    for i in 0..parents.len() {
        parents[i] = root(&mut parents, i);
    }
    parents
}

// A global checksum cannot detect moving stock between disconnected vessels.
pub(super) fn audit(spec: &FieldSpec, field: &Field) -> Result<(), String> {
    let water = |l: &Link| l.rate != 0 && (l.pump || l.diffuse != 0);
    let groups = components(spec, water);
    let mut balances = vec![0i64; groups.len()];
    for (i, c) in spec.cells.iter().enumerate() {
        balances[groups[i]] += i64::from(c.water) - i64::from(field.cells[i].water);
    }
    if balances.iter().any(|&b| b != 0) {
        return Err(stale());
    }
    let groups = components(spec, |l| water(l) || l.conduct != 0);
    let mut energy = vec![(0i128, 0u64); groups.len()];
    for (i, c) in spec.cells.iter().enumerate() {
        let (balance, heaters) = &mut energy[groups[i]];
        *balance += i128::from(field.cells[i].heat) - i128::from(c.heat);
        *heaters += u64::from(!c.heater.is_empty());
    }
    let mut supplied = 0;
    let mut removed = 0;
    for (balance, heaters) in energy {
        let exposure = i128::from(heaters) * i128::from(field.tick);
        if balance > 50 * exposure || -balance > 25 * exposure {
            return Err(stale());
        }
        supplied += balance.max(0);
        removed += (-balance).max(0);
    }
    if supplied > i128::from(field.supplied) || removed > i128::from(field.removed) {
        return Err(stale());
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub(super) struct Split {
    pub passive: Vec<usize>,
    pub cells: Vec<usize>,
    pub links: Vec<usize>,
}

impl Split {
    // Collect the largest family of closed equal-capacity components. Read-only
    // observers in the general solver still see exactly the previous cut.
    pub fn compile(spec: &FieldSpec, supports: &[(usize, usize)]) -> Option<(Self, Passive)> {
        if spec.cells.len() < 128 || spec.uniform() {
            return None;
        }
        let groups = components(spec, |_| true);
        let mut skip = vec![false; groups.len()];
        for (i, c) in spec.cells.iter().enumerate() {
            if !c.heater.is_empty() || c.capacity != spec.cells[groups[i]].capacity {
                skip[groups[i]] = true;
            }
        }
        for &(a, b) in supports {
            skip[groups[a]] = true;
            skip[groups[b]] = true;
        }
        for l in &spec.links {
            if l.pump || !l.valve.is_empty() || !l.watch.is_empty() {
                skip[groups[l.from as usize]] = true;
            }
        }
        let mut counts = std::collections::BTreeMap::new();
        for (c, &g) in spec.cells.iter().zip(&groups) {
            if !skip[g] {
                *counts.entry(c.capacity).or_insert(0usize) += 1;
            }
        }
        let (capacity, size) = counts.into_iter().max_by_key(|&(_, n)| n)?;
        if size < 128 || size * 2 < groups.len() {
            return None;
        }
        let (passive, cells): (Vec<_>, Vec<_>) = (0..groups.len())
            .partition(|&i| !skip[groups[i]] && spec.cells[i].capacity == capacity);
        let mut mapped = vec![None; groups.len()];
        for (index, &i) in passive.iter().enumerate() {
            mapped[i] = Some(index as u16);
        }
        let mut links = Vec::new();
        let faces = spec.links.iter().enumerate().filter_map(|(index, l)| {
            if let Some(a) = mapped[l.from as usize] {
                Some((a, mapped[l.to as usize].unwrap(), l))
            } else {
                links.push(index);
                None
            }
        });
        let plan = Passive::selected(passive.iter().map(|&i| &spec.cells[i]), faces);
        Some((
            Self {
                passive,
                cells,
                links,
            },
            plan,
        ))
    }

    pub fn bytes(&self) -> usize {
        (self.passive.capacity() + self.cells.capacity() + self.links.capacity())
            * size_of::<usize>()
    }
}
