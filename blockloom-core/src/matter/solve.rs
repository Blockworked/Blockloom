use super::*;
mod components;
mod pair;
mod passive;
use components::Split;
pub use pair::PumpPair;
use passive::Passive;

/// One store is one stable owner. Heat is in fictional energy tokens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub water: u32,
    pub heat: u64,
    pub changed: u64,
    pub first_wet: Option<u64>,
    pub open: bool,
    pub supported: u64,
}

fn resolve(cells: &mut [Inventory], spec: &FieldSpec, order: &[(usize, usize)]) {
    for &(child, parent) in order {
        cells[parent].supported += cells[child].stress(&spec.cells[child]);
    }
}

fn watchers(spec: &FieldSpec) -> Vec<Option<usize>> {
    if spec.links.iter().all(|l| l.watch.is_empty()) {
        return vec![None; spec.links.len()];
    }
    let ids: std::collections::HashMap<_, _> = spec
        .cells
        .iter()
        .enumerate()
        .map(|(i, c)| (&c.id, i))
        .collect();
    spec.links
        .iter()
        .map(|l| ids.get(&l.watch).copied())
        .collect()
}
/// Read together at publication, apart from names and control strings.
#[derive(Debug, Clone, Copy)]
struct Thresholds {
    wet_at: u32,
    latent: u32,
    strength: u32,
    load: u32,
}

impl From<&CellSpec> for Thresholds {
    fn from(c: &CellSpec) -> Self {
        Self {
            wet_at: c.wet_at,
            latent: c.latent,
            strength: c.strength,
            load: c.load,
        }
    }
}
impl Thresholds {
    fn flags(self, s: &Inventory) -> u8 {
        let wet = self.wet_at != 0 && s.water >= self.wet_at;
        let hot = s.heat >= 1000 + u64::from(self.latent);
        let strength = self.strength >> u32::from(wet);
        let stress = s.supported + u64::from(s.water) + u64::from(self.load);
        let failed = self.strength > 0 && stress > u64::from(strength);
        wet as u8 | ((hot as u8) << 1) | ((failed as u8) << 2)
    }
}

impl Inventory {
    fn record(
        &mut self,
        c: Thresholds,
        index: usize,
        before: u8,
        tick: u64,
        events: &mut Vec<Transition>,
    ) {
        let after = c.flags(self);
        if before != after {
            if after & 1 != 0 {
                self.first_wet.get_or_insert(tick);
            }
            self.changed = tick;
            events.push(Transition {
                cell: index as u32,
                before,
                after,
            });
        }
    }
    fn wet(&self, c: &CellSpec) -> bool {
        self.flags(c) & 1 != 0
    }
    fn hot(&self, c: &CellSpec) -> bool {
        self.flags(c) & 2 != 0
    }
    fn temperature(&self, c: &CellSpec) -> u64 {
        self.heat.min(1000) + self.heat.saturating_sub(1000 + u64::from(c.latent))
    }
    fn stress(&self, c: &CellSpec) -> u64 {
        self.supported + u64::from(self.water) + u64::from(c.load)
    }
    fn flags(&self, c: &CellSpec) -> u8 {
        Thresholds::from(c).flags(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transition {
    pub cell: u32,
    /// Bit 0 wet, bit 1 hot, bit 2 over the bearing limit.
    pub before: u8,
    pub after: u8,
}

/// A quiescent cut. Link order is authored priority, not message arrival order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    recipe: [u8; 32],
    pub tick: u64,
    pub topology: u64,
    pub supplied: u64,
    pub removed: u64,
    #[serde(default, skip_serializing_if = "super::zero")]
    sites: u32,
    cells: Vec<Inventory>,
    gates: Vec<bool>,
    events: Vec<Transition>,
}

const LIMIT: u64 = i64::MAX as u64 / 4;
fn stale() -> String {
    "Material state does not match its recipe: restore the matching save or start a new world"
        .into()
}
fn exhausted() -> String {
    "Material counters exhausted: restore a smaller save or start a new world".into()
}

impl Field {
    pub fn new(spec: &FieldSpec) -> Result<Self, String> {
        spec.validate()?;
        let mut cells = spec
            .cells
            .iter()
            .map(|c| {
                let mut s = Inventory {
                    water: c.water,
                    heat: c.heat.into(),
                    ..Default::default()
                };
                s.first_wet = s.wet(c).then_some(0);
                s
            })
            .collect::<Vec<_>>();
        resolve(&mut cells, spec, &spec.supports()?);
        let mut f = Self {
            recipe: spec.identity(),
            tick: 0,
            topology: 0,
            supplied: 0,
            removed: 0,
            sites: 0,
            cells,
            gates: vec![],
            events: vec![],
        };
        for (l, watch) in spec.links.iter().zip(watchers(spec)) {
            let open = l.valve.is_empty()
                && watch.is_none_or(|i| l.when.matches(f.cells[i].flags(&spec.cells[i])));
            f.gates.push(open);
            if open && !l.pump {
                f.cells[l.to as usize].open = true;
            }
        }
        Ok(f)
    }
    pub fn inventories(&self) -> &[Inventory] {
        &self.cells
    }
    /// One bit per site in recipe order. One means the destination was installed.
    pub fn site_mask(&self) -> u32 {
        self.sites
    }
    /// Changes at this tick only. Read after acceptance, once per tick.
    pub fn transitions(&self) -> &[Transition] {
        &self.events
    }
    /// Heap storage of this accepted cut, excluding allocator overhead.
    pub fn storage_bytes(&self) -> usize {
        self.cells.capacity() * size_of::<Inventory>()
            + self.gates.capacity()
            + self.events.capacity() * size_of::<Transition>()
    }
    /// Checks the entire recipe. For repeated reads use Stepper::read.
    pub fn read(&self, spec: &FieldSpec, id: &str, property: &str) -> Option<i64> {
        if spec.identity() != self.recipe {
            return None;
        }
        let i = spec.cells.iter().position(|c| c.id == id)?;
        self.at(spec, i, property)
    }
    fn at(&self, spec: &FieldSpec, i: usize, property: &str) -> Option<i64> {
        let c = &spec.cells[i];
        let s = self.cells.get(i)?;
        Some(match property {
            "tick" => self.tick.try_into().ok()?,
            "water" => s.water.into(),
            "capacity" => c.capacity.into(),
            "heat" => s.heat.try_into().ok()?,
            "temperature" => s.temperature(c).try_into().ok()?,
            "latent" => (s.heat - s.temperature(c)).try_into().ok()?,
            "supplied" => self.supplied.try_into().ok()?,
            "removed" => self.removed.try_into().ok()?,
            "supported" => s.supported.try_into().ok()?,
            "first_wet" => match s.first_wet {
                Some(t) => t.try_into().ok()?,
                None => -1,
            },
            "stress" => s.stress(c) as i64,
            "wet" => s.wet(c).into(),
            "hot" => s.hot(c).into(),
            "failed" => (s.flags(c) & 4 != 0).into(),
            "changed" => s.changed as i64,
            "open" => s.open.into(),
            "moved" => spec
                .sites
                .iter()
                .position(|site| site.cell == c.id)
                .map_or(0, |j| i64::from((self.sites >> j) & 1)),
            "topology" => self.topology as i64,
            _ => return None,
        })
    }
    pub fn validate(&self, spec: &FieldSpec) -> Result<(), String> {
        let initial = Field::new(spec)?;
        if self.recipe != initial.recipe
            || self.cells.len() != spec.cells.len()
            || self.gates.len() != spec.links.len()
            || self.tick > LIMIT
            || self.topology > self.tick
            || self.sites >> spec.sites.len() != 0
            || self.removed > LIMIT
            || self.supplied > LIMIT
        {
            return Err(stale());
        }
        let exposure = self
            .tick
            .saturating_mul(spec.cells.iter().filter(|c| !c.heater.is_empty()).count() as u64);
        if !self.supplied.is_multiple_of(50)
            || self.supplied / 50 + self.removed.div_ceil(25) > exposure
        {
            return Err(stale());
        }
        components::audit(spec, self)?;
        let mut checked = self.cells.clone();
        for c in &mut checked {
            c.supported = 0
        }
        resolve(&mut checked, spec, &spec.supports()?);
        if checked != self.cells {
            return Err(stale());
        }
        let same = self.gates == initial.gates && self.sites == 0;
        if self.tick == 0 && *self != initial
            || self.topology == 0 && !same
            || self.topology == 1 && same
        {
            return Err(stale());
        }
        let mut open = vec![false; self.cells.len()];
        for (l, &on) in spec.links.iter().zip(&self.gates) {
            if l.valve.is_empty() && l.watch.is_empty() && !on {
                return Err(stale());
            }
            if on && !l.pump {
                open[l.to as usize] = true
            }
        }
        let (mut water, mut heat) = (0i64, i128::from(self.supplied) - i128::from(self.removed));
        let mut previous = Vec::with_capacity(self.cells.len());
        for (i, ((s, c), open)) in self.cells.iter().zip(&spec.cells).zip(open).enumerate() {
            if (c.wet_at > 0 && c.water >= c.wet_at) != (s.first_wet == Some(0))
                || s.water > c.capacity
                || s.heat > LIMIT
                || s.changed > self.tick
                || s.open != open
                || s.first_wet.is_some_and(|t| t > s.changed || c.wet_at == 0)
                || s.wet(c) && s.first_wet.is_none()
            {
                return Err(stale());
            }
            let flags = s.flags(c);
            if s.changed == 0 && flags != initial.cells[i].flags(c) {
                return Err(stale());
            }
            previous.push(flags);
            water += i64::from(c.water) - i64::from(s.water);
            heat += i128::from(c.heat) - i128::from(s.heat);
        }
        if water != 0 || heat != 0 || self.events.windows(2).any(|w| w[0].cell >= w[1].cell) {
            return Err(stale());
        }
        if self.tick > 0
            && self.cells.iter().filter(|s| s.changed == self.tick).count() != self.events.len()
        {
            return Err(stale());
        }
        for e in &self.events {
            let i = e.cell as usize;
            if i >= self.cells.len()
                || e.before > 7
                || e.before == e.after
                || self.cells[i].changed != self.tick
                || previous[i] != e.after
                || e.before & 4 != 0 && spec.cells[i].strength == 0
                || e.before & 1 != 0 && self.cells[i].first_wet.is_none_or(|t| t >= self.tick)
                || self.cells[i].first_wet == Some(self.tick) && e.after & 1 == 0
                || self.tick == 1 && e.before != initial.cells[i].flags(&spec.cells[i])
            {
                return Err(stale());
            }
            previous[i] = e.before;
        }
        // A watcher reads the pre-transition state. Every valve has one sampled value.
        let mut valves = std::collections::HashMap::new();
        for ((l, &on), watch) in spec.links.iter().zip(&self.gates).zip(watchers(spec)) {
            if watch.is_some_and(|i| !l.when.matches(previous[i])) {
                if on {
                    return Err(stale());
                }
            } else if l.valve.is_empty() {
                if !on {
                    return Err(stale());
                }
            } else if valves.insert(&l.valve, on).is_some_and(|last| last != on) {
                return Err(stale());
            }
        }
        for (i, site) in spec.sites.iter().enumerate() {
            if self.sites & (1 << i) == 0 && valves.get(&site.valve) == Some(&true) {
                return Err(stale());
            }
        }
        Ok(())
    }
    /// Convenient for small recipes. Reuse a Stepper for a large field.
    pub fn step(
        &mut self,
        spec: &FieldSpec,
        control: impl Fn(&str, &str) -> i64,
    ) -> Result<(), String> {
        Stepper::new(spec)?.step(self, control)
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct Budget {
    sent: u32,
    received: u32,
    heat: i64,
}

/// Reusable scratch. No pending proposal owns matter.
#[derive(Clone, Debug)]
pub struct Stepper {
    spec: std::sync::Arc<FieldSpec>,
    passive: Option<Passive>,
    split: Option<Split>,
    carried: Option<usize>,
    by_name: Vec<u16>,
    watch: Vec<Option<usize>>,
    controls: std::collections::BTreeMap<String, bool>,
    recipe: [u8; 32],
    supports: Vec<(usize, usize)>,
    budgets: Vec<Budget>,
    next: Vec<Inventory>,
    gates: Vec<bool>,
    events: Vec<Transition>,
}

impl Stepper {
    pub fn new(spec: &FieldSpec) -> Result<Self, String> {
        Self::compile(spec, true)
    }
    fn compile(spec: &FieldSpec, compact: bool) -> Result<Self, String> {
        spec.validate()?;
        let mut by_name: Vec<_> = (0..spec.cells.len() as u16).collect();
        by_name.sort_unstable_by_key(|&i| &spec.cells[i as usize].id);
        let supports = spec.supports()?;
        let (split, passive) = if !compact {
            (None, None)
        } else if let Some(plan) = Passive::compile(spec) {
            (None, Some(plan))
        } else if let Some((split, plan)) = Split::compile(spec, &supports) {
            (Some(split), Some(plan))
        } else {
            (None, None)
        };
        let (n, links, watch) = if passive.is_some() && split.is_none() {
            (0, 0, vec![])
        } else {
            (spec.cells.len(), spec.links.len(), watchers(spec))
        };
        Ok(Self {
            by_name,
            passive,
            split,
            carried: spec.carried().map(|(i, _)| i),
            watch,
            supports,
            spec: std::sync::Arc::new(spec.clone()),
            controls: spec
                .controls()
                .map(|(_, k)| (k.to_owned(), false))
                .collect(),
            recipe: spec.identity(),
            budgets: vec![Budget::default(); n],
            next: vec![Inventory::default(); n],
            gates: vec![true; links],
            events: Vec::with_capacity(n),
        })
    }
    /// Force the general solver as an equal-output control.
    pub fn full(spec: &FieldSpec) -> Result<Self, String> {
        if spec.substeps != 1 {
            return Err(
                "Full control uses one step: compare refinement with the spectral reference".into(),
            );
        }
        Self::compile(spec, false)
    }
    /// Resolve against the compiled recipe without scanning a large field per drive.
    pub fn read(&self, field: &Field, id: &str, property: &str) -> Option<i64> {
        if self.recipe != field.recipe {
            return None;
        }
        let pos = self
            .by_name
            .binary_search_by(|&i| self.spec.cells[i as usize].id.as_str().cmp(id))
            .ok()?;
        field.at(&self.spec, self.by_name[pos] as usize, property)
    }
    /// Recipe and index allocations. Excludes allocator, Arc and map node overhead.
    pub fn plan_bytes(&self) -> usize {
        let s = &self.spec;
        size_of::<FieldSpec>()
            + s.region.capacity()
            + s.checkpoint_plugin.capacity()
            + s.checkpoint_slot.capacity()
            + s.carried_cell.capacity()
            + s.cells.capacity() * size_of::<CellSpec>()
            + s.cells
                .iter()
                .map(|c| c.id.capacity() + c.heater.capacity() + c.rests_on.capacity())
                .sum::<usize>()
            + s.links.capacity() * size_of::<Link>()
            + s.links
                .iter()
                .map(|l| l.watch.capacity() + l.valve.capacity())
                .sum::<usize>()
            + s.terrain_supports.capacity() * size_of::<String>()
            + s.terrain_supports
                .iter()
                .map(String::capacity)
                .sum::<usize>()
            + s.bindings.capacity() * size_of::<Binding>()
            + s.bindings
                .iter()
                .map(|b| b.actor.capacity() + b.cell.capacity() + b.property.capacity())
                .sum::<usize>()
            + self.controls.keys().map(String::capacity).sum::<usize>()
            + self.by_name.capacity() * size_of::<u16>()
            + self.watch.capacity() * size_of::<Option<usize>>()
            + self.passive.as_ref().map_or(0, Passive::plan_bytes)
            + self.split.as_ref().map_or(0, Split::bytes)
            + self.supports.capacity() * size_of::<(usize, usize)>()
    }
    pub fn scratch_bytes(&self) -> usize {
        self.passive.as_ref().map_or(0, Passive::scratch_bytes)
            + self.budgets.capacity() * size_of::<Budget>()
            + self.next.capacity() * size_of::<Inventory>()
            + self.gates.capacity()
            + self.events.capacity() * size_of::<Transition>()
    }
    pub fn step(
        &mut self,
        field: &mut Field,
        control: impl Fn(&str, &str) -> i64,
    ) -> Result<(), String> {
        self.observed(field, control, None)
    }

    pub(crate) fn observed(
        &mut self,
        field: &mut Field,
        control: impl Fn(&str, &str) -> i64,
        sites: Option<u32>,
    ) -> Result<(), String> {
        if self.spec.sites.is_empty() != sites.is_none()
            || sites.unwrap_or(0) >> self.spec.sites.len() != 0
        {
            return Err(
                "Missing terrain observations: use Play with the linked shared save provider"
                    .into(),
            );
        }
        let sites = sites.unwrap_or(0);
        let topology = field.topology;
        self.integrate(field, control, sites)?;
        if sites != field.sites {
            field.topology = topology + 1;
            field.sites = sites;
        }
        Ok(())
    }

    fn integrate(
        &mut self,
        field: &mut Field,
        control: impl Fn(&str, &str) -> i64,
        sites: u32,
    ) -> Result<(), String> {
        let spec = &*self.spec;
        if field.recipe != self.recipe
            || field.cells.len() != spec.cells.len()
            || field.gates.len() != spec.links.len()
        {
            return Err(stale());
        }
        if field.tick >= LIMIT
            || field.topology > field.tick
            || field.supplied > LIMIT
            || field.removed > LIMIT
        {
            return Err(exhausted());
        }
        for (k, on) in &mut self.controls {
            *on = control(&spec.region, k) > 0;
        }
        for (i, site) in spec.sites.iter().enumerate() {
            if sites & (1 << i) == 0 {
                *self.controls.get_mut(&site.valve).unwrap() = false;
            }
        }
        if self.split.is_none()
            && let Some(plan) = &mut self.passive
        {
            return plan.advance(spec, field, None, &self.controls);
        }
        let split = self.split.as_ref();
        let cells = || {
            (0..split.map_or(spec.cells.len(), |s| s.cells.len()))
                .map(|i| split.map_or(i, |s| s.cells[i]))
        };
        let links = || {
            (0..split.map_or(spec.links.len(), |s| s.links.len()))
                .map(|i| split.map_or(i, |s| s.links[i]))
        };
        let tick = field.tick + 1;
        self.events.clear();
        for i in cells() {
            self.budgets[i] = Budget::default();
            self.next[i] = field.cells[i];
            let (s, c) = (&mut self.next[i], &spec.cells[i]);
            if s.water > c.capacity || s.heat > LIMIT || s.supported > LIMIT {
                return Err(stale());
            }
            s.open = false;
            s.supported = 0;
        }
        // Reserve from the old state. Neither arrivals nor vacated space can be spent.
        let mut changed = false;
        for link in links() {
            let (l, watch) = (&spec.links[link], self.watch[link]);
            let enabled = (l.valve.is_empty() || self.controls[&l.valve])
                && watch.is_none_or(|i| l.when.matches(field.cells[i].flags(&spec.cells[i])));
            self.gates[link] = enabled;
            changed |= field.gates[link] != enabled;
            if !enabled {
                continue;
            }
            let (mut a, mut b) = (l.from as usize, l.to as usize);
            if !l.pump {
                self.next[b].open = true
            }
            if l.rate == 0 {
                continue;
            }
            let mut amount = l.rate;
            if !l.pump {
                let (ca, cb) = (spec.cells[a].capacity, spec.cells[b].capacity);
                let (wa, wb) = (field.cells[a].water, field.cells[b].water);
                let request = if ca == cb {
                    if wa < wb {
                        std::mem::swap(&mut a, &mut b)
                    }
                    u64::from(wa.abs_diff(wb)) * u64::from(l.diffuse) / 1000
                } else {
                    let left = u64::from(wa) * u64::from(cb);
                    let right = u64::from(wb) * u64::from(ca);
                    if left < right {
                        std::mem::swap(&mut a, &mut b)
                    }
                    let gap = left.abs_diff(right);
                    let scale = u64::from(ca.max(cb)) * 1000;
                    if let Some(n) = gap.checked_mul(l.diffuse.into()) {
                        n / scale
                    } else {
                        (u128::from(gap) * u128::from(l.diffuse) / u128::from(scale)) as u64
                    }
                };
                amount = amount.min(request as u32);
            }
            let donor = &field.cells[a];
            amount = amount
                .min(donor.water - self.budgets[a].sent)
                .min(spec.cells[b].capacity - field.cells[b].water - self.budgets[b].received);
            if amount == 0 {
                continue;
            }
            // The stationary matrix has capacity units of thermal ballast.
            let ballast = u64::from(spec.cells[a].capacity + donor.water);
            let heat = match donor.heat.checked_mul(u64::from(amount)) {
                Some(n) if n < ballast => 0,
                Some(n) => (n / ballast) as i64,
                None => (u128::from(donor.heat) * u128::from(amount) / u128::from(ballast)) as i64,
            };
            self.budgets[a].sent += amount;
            self.budgets[b].received += amount;
            self.budgets[a].heat -= heat;
            self.budgets[b].heat = self.budgets[b]
                .heat
                .checked_add(heat)
                .ok_or_else(exhausted)?;
        }
        if let Some(i) = self.carried
            && self.budgets[i].sent != 0
            && self.budgets[i].received != 0
        {
            return Err("Opposing moving transfers cannot share one impulse: close either the inlet or the return".into());
        }
        for i in cells() {
            let (s, d) = (&mut self.next[i], &mut self.budgets[i]);
            s.water = s.water - d.sent + d.received;
            s.heat = s.heat.checked_add_signed(d.heat).ok_or_else(exhausted)?;
            if s.heat > LIMIT {
                return Err(exhausted());
            }
            d.heat = 0;
        }
        // A second frozen phase conducts after transport. No trigger sees this stage.
        for link in links() {
            let l = &spec.links[link];
            if !self.gates[link] || l.conduct == 0 {
                continue;
            }
            let (a, b) = (l.from as usize, l.to as usize);
            let temp = |i: usize| self.next[i].temperature(&spec.cells[i]) as i64;
            let delta = temp(a) - temp(b);
            let flux = if let Some(v) = delta.checked_mul(l.conduct.into()) {
                v / 1000
            } else {
                (i128::from(delta) * i128::from(l.conduct) / 1000) as i64
            };
            self.budgets[a].heat -= flux;
            self.budgets[b].heat += flux;
        }
        resolve(&mut self.next, spec, &self.supports);
        let (mut supplied, mut removed) = (field.supplied, field.removed);
        for i in cells() {
            let (s, c) = (&mut self.next[i], &spec.cells[i]);
            s.heat = s
                .heat
                .checked_add_signed(self.budgets[i].heat)
                .ok_or_else(exhausted)?;
            if !c.heater.is_empty() {
                if self.controls[&c.heater] {
                    supplied += 50;
                    s.heat += 50;
                } else {
                    let loss = s.heat.min(25);
                    removed += loss;
                    s.heat -= loss;
                }
            }
            if s.heat > LIMIT || supplied > LIMIT || removed > LIMIT {
                return Err(exhausted());
            }
            let before = field.cells[i].flags(c);
            s.record(c.into(), i, before, tick, &mut self.events);
        }
        if let (Some(split), Some(plan)) = (split, &mut self.passive) {
            // No fallible work after the first publication.
            plan.advance(spec, field, Some(&split.passive), &self.controls)?;
            for i in cells() {
                field.cells[i] = self.next[i];
            }
            for i in links() {
                field.gates[i] = self.gates[i];
            }
            if !self.events.is_empty() {
                field.events.append(&mut self.events);
                field.events.sort_unstable_by_key(|e| e.cell);
            }
        } else {
            field.tick = tick;
            std::mem::swap(&mut field.cells, &mut self.next);
            std::mem::swap(&mut field.gates, &mut self.gates);
            std::mem::swap(&mut field.events, &mut self.events);
        }
        field.topology += u64::from(changed);
        field.supplied = supplied;
        field.removed = removed;
        Ok(())
    }
}
