//! For equal capacities, each outgoing request is at most w * diffuse / 1000.
//! The same bound on free space covers receipts. No reservations are needed.
use super::*;

#[derive(Debug, Clone)]
pub(super) struct Passive {
    faces: Faces,
    valves: Vec<usize>,
    switched: Vec<Face>,
    outlets: Vec<u16>,
    thresholds: Vec<Thresholds>,
    amounts: Vec<i32>,
    net: Vec<i32>,
    capacity: u32,
    energy: i64,
    max_rate: u32,
    latent: bool,
    temperature: Vec<i64>,
    heat: Vec<i64>,
}

#[derive(Debug, Clone, Copy)]
struct Face {
    a: u16,
    b: u16,
    rate: i32,
    diffuse: u16,
    conduct: u16,
}

impl Face {
    fn new(a: u16, b: u16, l: &Link, capacity: u32) -> Self {
        Self {
            a,
            b,
            rate: l.rate.min(capacity) as i32,
            diffuse: l.diffuse as u16,
            conduct: l.conduct as u16,
        }
    }
}

#[derive(Debug, Clone)]
enum Faces {
    List(Vec<Face>),
    Runs(Vec<(Face, u16)>),
}

impl Faces {
    // Every flux depends only on the frozen inputs. A regular grid can walk
    // contiguous spans without carrying two indices and coefficients per face.
    fn compile(mut list: Vec<Face>) -> Self {
        if list.len() < 128 {
            return Self::List(list);
        }
        for f in &mut list {
            if f.a > f.b {
                std::mem::swap(&mut f.a, &mut f.b);
            }
        }
        let key = |f: &Face| (f.b - f.a, f.rate, f.diffuse, f.conduct);
        list.sort_unstable_by_key(|f| (key(f), f.a));
        let mut runs: Vec<(Face, u16)> = Vec::new();
        for &face in &list {
            if let Some((start, count)) = runs.last_mut()
                && key(start) == key(&face)
                && start.a + *count == face.a
            {
                *count += 1;
            } else {
                runs.push((face, 1));
                if runs.len() * 4 > list.len() {
                    return Self::List(list);
                }
            }
        }
        Self::Runs(runs)
    }

    fn each(&self, switched: &[Face], mut visit: impl FnMut(usize, usize, Face)) {
        for &f in switched {
            visit(f.a as usize, f.b as usize, f);
        }
        match self {
            Self::List(faces) => {
                for &f in faces {
                    visit(f.a as usize, f.b as usize, f);
                }
            }
            Self::Runs(runs) => {
                for &(f, count) in runs {
                    for j in 0..usize::from(count) {
                        visit(f.a as usize + j, f.b as usize + j, f);
                    }
                }
            }
        }
    }
}

impl Passive {
    pub(super) fn compile(spec: &FieldSpec) -> Option<Self> {
        if !spec.equal_stores() {
            return None;
        }
        let mut plan = Self::selected(
            spec.cells.iter(),
            spec.links
                .iter()
                .filter(|l| l.valve.is_empty())
                .map(|l| (l.from as u16, l.to as u16, l)),
        );
        // Switched faces use the same frozen inputs. Only destinations without
        // a permanent inlet need their open bit reset on the next cut.
        let mut outlets = vec![false; spec.cells.len()];
        for (index, l) in spec
            .links
            .iter()
            .enumerate()
            .filter(|(_, l)| !l.valve.is_empty())
        {
            plan.valves.push(index);
            plan.max_rate = plan.max_rate.max(l.rate.min(plan.capacity));
            outlets[l.to as usize] = true;
        }
        if !plan.valves.is_empty() {
            for l in spec.links.iter().filter(|l| l.valve.is_empty()) {
                outlets[l.to as usize] = false;
            }
            plan.switched.reserve(plan.valves.len());
            plan.outlets = outlets
                .iter()
                .enumerate()
                .filter_map(|(i, on)| on.then_some(i as u16))
                .collect();
        }
        Some(plan)
    }

    pub(super) fn selected<'a>(
        cells: impl ExactSizeIterator<Item = &'a CellSpec> + Clone,
        links: impl Iterator<Item = (u16, u16, &'a Link)>,
    ) -> Self {
        let count = cells.len();
        let capacity = cells.clone().next().unwrap().capacity;
        // A closed field begins with at most 32768 * u32::MAX energy tokens.
        let energy = cells.clone().map(|c| i64::from(c.heat)).sum();
        let heated = if energy == 0 { 0 } else { count };
        let faces: Vec<_> = links
            .filter(|(_, _, l)| (l.rate != 0 && l.diffuse != 0) || (heated != 0 && l.conduct != 0))
            .map(|(a, b, l)| Face::new(a, b, l, capacity))
            .collect();
        Self {
            max_rate: faces.iter().map(|f| f.rate as u32).max().unwrap_or(0),
            faces: Faces::compile(faces),
            valves: Vec::new(),
            switched: Vec::new(),
            outlets: Vec::new(),
            thresholds: cells.clone().map(Thresholds::from).collect(),
            amounts: vec![0; count],
            net: vec![0; count],
            capacity,
            energy,
            latent: cells.clone().any(|c| c.latent > 0),
            temperature: vec![0; heated],
            heat: vec![0; heated],
        }
    }

    pub(super) fn plan_bytes(&self) -> usize {
        let faces = match &self.faces {
            Faces::List(v) => v.capacity() * size_of::<Face>(),
            Faces::Runs(v) => v.capacity() * size_of::<(Face, u16)>(),
        };
        faces
            + self.thresholds.capacity() * size_of::<Thresholds>()
            + self.valves.capacity() * size_of::<usize>()
            + self.outlets.capacity() * size_of::<u16>()
    }

    pub(super) fn scratch_bytes(&self) -> usize {
        (self.amounts.capacity() + self.net.capacity()) * size_of::<i32>()
            + (self.temperature.capacity() + self.heat.capacity()) * size_of::<i64>()
            + self.switched.capacity() * size_of::<Face>()
    }

    pub(super) fn advance(
        &mut self,
        spec: &FieldSpec,
        f: &mut Field,
        selected: Option<&[usize]>,
        controls: &std::collections::BTreeMap<String, bool>,
    ) -> Result<(), String> {
        self.switched.clear();
        for &idx in &self.valves {
            let l = &spec.links[idx];
            if controls[&l.valve] {
                self.switched
                    .push(Face::new(l.from as u16, l.to as u16, l, self.capacity));
            }
        }
        match (self.energy != 0, spec.substeps) {
            (true, 1) => self.pass::<1, true>(f, selected),
            (false, 1) => self.pass::<1, false>(f, selected),
            (false, 2) => self.pass::<2, false>(f, selected),
            (false, 4) => self.pass::<4, false>(f, selected),
            (false, 8) => self.pass::<8, false>(f, selected),
            _ => Err(stale()),
        }?;
        let mut changed = false;
        for &idx in &self.valves {
            let open = controls[&spec.links[idx].valve];
            changed |= f.gates[idx] != open;
            f.gates[idx] = open;
        }
        for &i in &self.outlets {
            f.cells[i as usize].open = false;
        }
        for face in &self.switched {
            f.cells[face.b as usize].open = true;
        }
        f.topology += u64::from(changed);
        Ok(())
    }

    fn pass<const N: i32, const HEAT: bool>(
        &mut self,
        f: &mut Field,
        selected: Option<&[usize]>,
    ) -> Result<(), String> {
        let mut balance = self.energy as u64;
        let mut hottest = 0;
        let index = |i: usize| selected.map_or(i, |slots| slots[i]);
        for (i, value) in self.amounts.iter_mut().enumerate() {
            let s = &f.cells[index(i)];
            if s.water > self.capacity || s.supported != 0 || s.heat > balance {
                return Err(stale());
            }
            *value = s.water as i32;
            if HEAT {
                balance -= s.heat;
                hottest = hottest.max(s.heat);
                self.temperature[i] = s.heat as i64;
                self.heat[i] = s.heat as i64;
            }
        }
        if balance != 0 {
            return Err(stale());
        }
        // If even the hottest donor cannot send one token, all rounded shares are zero.
        let advect =
            HEAT && hottest.saturating_mul(u64::from(self.max_rate)) >= u64::from(self.capacity);
        for pass in 0..N {
            self.net.fill(0);
            self.faces
                .each(&self.switched, |a, b, Face { rate, diffuse, .. }| {
                    let diff = self.amounts[a] - self.amounts[b];
                    if diff == 0 {
                        return;
                    }
                    let request =
                        (i64::from(diff) * i64::from(diffuse) / (1000 * i64::from(N))) as i32;
                    let rate = rate / N + i32::from(pass < rate % N);
                    let flux = request.clamp(-rate, rate);
                    self.net[a] -= flux;
                    self.net[b] += flux;
                    if advect && flux != 0 {
                        let (donor, receiver) = if flux > 0 { (a, b) } else { (b, a) };
                        let h = self.temperature[donor];
                        let amount = i64::from(flux.abs());
                        let ballast = i64::from(self.capacity) + i64::from(self.amounts[donor]);
                        let transfer = match h.checked_mul(amount) {
                            Some(n) if n < ballast => return,
                            Some(n) => n / ballast,
                            None => {
                                (i128::from(h) * i128::from(amount) / i128::from(ballast)) as i64
                            }
                        };
                        self.heat[donor] -= transfer;
                        self.heat[receiver] += transfer;
                    }
                });
            for (water, delta) in self.amounts.iter_mut().zip(&self.net) {
                *water += delta;
            }
        }
        if HEAT {
            if self.latent {
                for (i, t) in self.temperature.iter_mut().enumerate() {
                    let h = self.heat[i];
                    *t = h - (h - 1000).clamp(0, i64::from(self.thresholds[i].latent));
                }
            } else if advect {
                self.temperature.copy_from_slice(&self.heat);
            }
            self.faces
                .each(&self.switched, |a, b, Face { conduct, .. }| {
                    if conduct == 0 {
                        return;
                    }
                    let delta = self.temperature[a] - self.temperature[b];
                    let transfer = delta * i64::from(conduct) / 1000;
                    self.heat[a] -= transfer;
                    self.heat[b] += transfer;
                });
        }
        f.events.clear();
        f.tick += 1;
        for (i, &water) in self.amounts.iter().enumerate() {
            let slot = index(i);
            let s = &mut f.cells[slot];
            let heat = if HEAT { self.heat[i] as u64 } else { 0 };
            if water as u32 == s.water && heat == s.heat {
                continue;
            }
            let c = self.thresholds[i];
            let before = c.flags(s);
            s.water = water as u32;
            s.heat = heat;
            s.record(c, slot, before, f.tick, &mut f.events);
        }
        Ok(())
    }
}
