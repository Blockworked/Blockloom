//! Finite, well-mixed stores. Living world owns time, commands and persistence.
//! Nothing here reads a renderer, a legacy water level or an actor's Moisture.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

mod solve;
pub use solve::{Field, Inventory, PumpPair, Stepper, Transition};

/// A fresh mesh host can reuse every numeric counter in an earlier process.
pub fn installation_id() -> [u8; 16] {
    *uuid::Uuid::new_v4().as_bytes()
}

/// A gameplay recipe. Endpoints are zero-based offsets in this immutable revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldSpec {
    pub version: u32,
    /// Closed equal-capacity water only. Events are still sampled once.
    #[serde(default = "one")]
    pub substeps: u32,
    pub region: String,
    pub cells: Vec<CellSpec>,
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bindings: Vec<Binding>,
    /// Installed, two-position terrain sites observed at the fixed frontier.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sites: Vec<Site>,
    /// A linked engine plugin to include in each explicit native save.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub checkpoint_plugin: String,
    /// Empty selects the ordinary default save slot at Play startup.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub checkpoint_slot: String,
    /// One store on a moving body. The field retains ownership of its contents.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub carried_cell: String,
    #[serde(default, skip_serializing_if = "zero")]
    pub grams_per_drop: u32,
    /// Static terrain actors whose native heightfields also support the server.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain_supports: Vec<String>,
}

fn one() -> u32 {
    1
}

fn zero(v: &u32) -> bool {
    *v == 0
}
impl Default for FieldSpec {
    fn default() -> Self {
        Self {
            version: 1,
            substeps: 1,
            region: String::new(),
            cells: vec![],
            links: vec![],
            bindings: vec![],
            sites: vec![],
            checkpoint_plugin: String::new(),
            checkpoint_slot: String::new(),
            carried_cell: String::new(),
            grams_per_drop: 0,
            terrain_supports: vec![],
        }
    }
}

/// Water tokens fill either open or pore space. Heat includes latent storage.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CellSpec {
    pub id: String,
    pub capacity: u32,
    pub water: u32,
    pub heat: u32,
    pub wet_at: u32,
    pub latent: u32,
    pub heater: String,
    /// Dry load on a unit bearing. Each water token adds one load unit.
    pub load: u32,
    /// Zero disables the bearing. A wet bearing retains half its dry limit.
    pub strength: u32,
    /// Transfer the entire static load to one other bearing, or ground it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rests_on: String,
}

/// A face can depend on the last accepted state of another cell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    #[default]
    Wet,
    Dry,
    Hot,
    Cold,
    Failed,
    Intact,
}
impl Response {
    fn matches(self, flags: u8) -> bool {
        match self {
            Self::Wet => flags & 1 != 0,
            Self::Dry => flags & 1 == 0,
            Self::Hot => flags & 2 != 0,
            Self::Cold => flags & 2 == 0,
            Self::Failed => flags & 4 != 0,
            Self::Intact => flags & 4 == 0,
        }
    }
}

/// A named valve must be positive. A watched cell must match the response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Link {
    pub from: u32,
    pub to: u32,
    pub valve: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub watch: String,
    pub when: Response,
    pub pump: bool,
    /// Maximum water tokens per interval. Pumps push in authored order.
    pub rate: u32,
    /// Passive water and heat coefficients in thousandths per interval.
    pub diffuse: u32,
    pub conduct: u32,
}
impl Default for Link {
    fn default() -> Self {
        Self {
            from: 0,
            to: 1,
            valve: String::new(),
            watch: String::new(),
            when: Response::Wet,
            pump: false,
            rate: 0,
            diffuse: 125,
            conduct: 0,
        }
    }
}

/// The cell keeps its inventory and history in either position. Only the second
/// position allows flow through the named valve, subject to its other controls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Site {
    pub cell: String,
    pub valve: String,
    pub from: [i32; 3],
    pub to: [i32; 3],
    pub before: u16,
    pub after: u16,
}

/// Translate an actor from its authored pose. This is a one-way drive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Binding {
    pub actor: String,
    pub cell: String,
    pub property: String,
    pub travel_mm: [i32; 3],
    pub full: i64,
}
impl Default for Binding {
    fn default() -> Self {
        Self {
            actor: String::new(),
            cell: String::new(),
            property: "water".into(),
            travel_mm: [0; 3],
            full: 1,
        }
    }
}

impl FieldSpec {
    pub fn demo() -> Self {
        let vessel = |id: &str, water| CellSpec {
            id: id.into(),
            water,
            capacity: 10000,
            ..Default::default()
        };
        let link = |from, to, valve: &str, pump| Link {
            from,
            to,
            valve: valve.into(),
            pump,
            rate: 120,
            ..Default::default()
        };
        Self {
            region: "yard".into(),
            cells: vec![
                vessel("left", 10000),
                vessel("right", 0),
                CellSpec {
                    id: "bank".into(),
                    capacity: 2000,
                    wet_at: 500,
                    latent: 250,
                    heater: "heat".into(),
                    load: 200,
                    strength: 1300,
                    ..Default::default()
                },
            ],
            links: vec![
                link(0, 1, "valve", false),
                link(1, 2, "dig", false),
                link(1, 0, "return", true),
                link(2, 0, "return", true),
            ],
            ..Default::default()
        }
    }
    pub fn controls(&self) -> impl Iterator<Item = (&str, &str)> {
        self.links
            .iter()
            .map(|l| &l.valve)
            .chain(self.cells.iter().map(|c| &c.heater))
            .filter(|k| !k.is_empty())
            .map(|k| (self.region.as_str(), k.as_str()))
    }
    // Process leaves first. A child cannot charge a shared support twice.
    fn supports(&self) -> Result<Vec<(usize, usize)>, String> {
        if self.cells.iter().all(|c| c.rests_on.is_empty()) {
            return Ok(vec![]);
        }
        let ids: std::collections::HashMap<_, _> = self
            .cells
            .iter()
            .enumerate()
            .map(|(i, c)| (&c.id, i))
            .collect();
        let mut incoming = vec![0usize; self.cells.len()];
        let mut parent = vec![None; self.cells.len()];
        for (i, c) in self.cells.iter().enumerate() {
            if !c.rests_on.is_empty() {
                let Some(&j) = ids.get(&c.rests_on) else {
                    return Err(format!(
                        "Missing support for {}: choose a known cell or leave it grounded",
                        c.id
                    ));
                };
                incoming[j] += 1;
                parent[i] = Some(j);
            }
        }
        let mut ready: Vec<_> = (0..parent.len()).filter(|&i| incoming[i] == 0).collect();
        let mut order = vec![];
        while let Some(i) = ready.pop() {
            if let Some(j) = parent[i] {
                order.push((i, j));
                incoming[j] -= 1;
                if incoming[j] == 0 {
                    ready.push(j)
                }
            }
        }
        if incoming.iter().any(|&n| n != 0) {
            return Err("Circular support: give each column a path to the ground".into());
        }
        Ok(order)
    }
    fn uniform(&self) -> bool {
        self.equal_stores() && self.links.iter().all(|l| l.valve.is_empty())
    }
    fn equal_stores(&self) -> bool {
        self.cells.iter().all(|c| {
            c.capacity == self.cells[0].capacity && c.heater.is_empty() && c.rests_on.is_empty()
        }) && self.links.iter().all(|l| !l.pump && l.watch.is_empty())
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || !(1..=32768).contains(&self.cells.len())
            || self.links.len() > 98304
            || self.bindings.len() > 256
        {
            return Err("Unsupported field: use version 1 with 1 to 32768 cells, at most 98304 links and 256 drives".into());
        }
        let name = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        };
        if !name(&self.region) || self.controls().any(|(_, s)| !name(s)) {
            return Err("Invalid control name: use short region and field IDs with letters, digits, underscores or hyphens".into());
        }
        if !self.checkpoint_plugin.is_empty()
            && (self.checkpoint_plugin.len() > 160
                || self.checkpoint_plugin.split('.').any(|s| !name(s)))
        {
            return Err("Invalid checkpoint plugin: use the installed plugin id".into());
        }
        if !self.checkpoint_slot.is_empty()
            && (self.checkpoint_plugin.is_empty()
                || self.checkpoint_slot == crate::save::DEFAULT_SLOT
                || crate::save::normalize_slot(&self.checkpoint_slot) != self.checkpoint_slot)
        {
            return Err("Invalid shared save slot: leave it blank for default or choose a plugin and a unique lowercase slot key of up to 32 characters".into());
        }
        if !matches!(self.substeps, 1 | 2 | 4 | 8)
            || self.substeps != 1 && (!self.uniform() || self.cells.iter().any(|c| c.heat != 0))
        {
            return Err("Unsupported refinement: use one step, or 2, 4 or 8 on closed equal capacity water without pumps, heating, supports or controls".into());
        }
        let mut ids = HashSet::new();
        for c in &self.cells {
            if !name(&c.id) || !ids.insert(&c.id) {
                return Err("Invalid cell ID: use unique names of up to 64 letters, digits, underscores or hyphens".into());
            }
            if !(1..=1_000_000_000).contains(&c.capacity)
                || c.water > c.capacity
                || c.wet_at > c.capacity
            {
                return Err(format!(
                    "Invalid storage in {}: set capacity between 1 and a billion and fit water and wet threshold inside it",
                    c.id
                ));
            }
        }
        self.supports()?;
        if !self.sites.is_empty() {
            if self.sites.len() > 16 || self.checkpoint_plugin.is_empty() {
                return Err("Missing terrain owner or too many sites: use a shared save plugin and up to 16 sites".into());
            }
            let mut owners = HashSet::new();
            let mut valves = HashSet::new();
            let mut occupied = HashSet::new();
            for site in &self.sites {
                if !ids.contains(&site.cell)
                    || site.cell == self.carried_cell
                    || !owners.insert(&site.cell)
                    || !occupied.insert(site.from)
                    || site.from != site.to && !occupied.insert(site.to)
                {
                    return Err("Ambiguous terrain site: choose a distinct stationary store and reserve both positions for that site".into());
                }
                if site.valve.is_empty()
                    || !valves.insert(&site.valve)
                    || !self.links.iter().any(|l| l.valve == site.valve)
                    || self.cells.iter().any(|c| c.heater == site.valve)
                {
                    return Err("Invalid site valve: select a named valve used by links and no other site or heater".into());
                }
                if site.before == 0
                    || site.after == 0
                    || site.from == site.to && site.before == site.after
                    || site.from[1] != site.to[1]
                    || site.from[0]
                        .abs_diff(site.to[0])
                        .saturating_add(site.from[2].abs_diff(site.to[2]))
                        > 1
                {
                    return Err("Invalid site geometry: use positive palette IDs and change in place or move one horizontal cell".into());
                }
            }
        }
        if !self.carried_cell.is_empty() || self.grams_per_drop != 0 {
            let Some((index, cell)) = self.carried() else {
                return Err(
                    "Missing carried cell: select a store or set grams per drop to zero".into(),
                );
            };
            if self.checkpoint_plugin.is_empty()
                || self.grams_per_drop == 0
                || u64::from(self.grams_per_drop) * u64::from(cell.capacity) > 1_000_000_000
                || cell.water != 0
                || !cell.rests_on.is_empty()
                || self.cells.iter().any(|c| c.rests_on == cell.id)
            {
                return Err("Invalid carried cell: select a shared plugin and an initially empty store without static supports, up to a billion grams at capacity".into());
            }
            let mut inlet = false;
            for l in self
                .links
                .iter()
                .filter(|l| l.rate != 0 && (l.to == index as u32 || l.from == index as u32))
            {
                if !l.pump || l.valve.is_empty() {
                    return Err("Uncontrolled moving load: connect the carried cell only through pumps with named valves".into());
                }
                inlet |= l.to == index as u32;
            }
            if !inlet {
                return Err("Carried cell has no inlet: add a pump and a valve".into());
            }
        }
        let mut weights = vec![(0u32, 0u32); self.cells.len()];
        for (i, l) in self.links.iter().enumerate() {
            if !l.watch.is_empty() && !ids.contains(&l.watch) {
                return Err(format!(
                    "Unknown condition on link {}: choose a cell to watch",
                    i + 1
                ));
            }
            if l.from == l.to || l.conduct > 1000 || l.diffuse > 1000 {
                return Err(format!(
                    "Invalid link {}: join distinct cells and use coefficients from 0 to 1000",
                    i + 1
                ));
            }
            for j in [l.from, l.to] {
                let Some((water, heat)) = weights.get_mut(j as usize) else {
                    return Err(format!(
                        "Missing endpoint on link {}: choose an existing cell",
                        i + 1
                    ));
                };
                if !l.pump && l.rate != 0 {
                    *water += l.diffuse
                }
                *heat += l.conduct;
                // Retain at least half the local weight. A full swap can cycle forever.
                if *water > 500 * self.substeps || *heat > 500 {
                    return Err(format!(
                        "Unstable exchange at {}: limit incident passive flow and heat exchange to 500 each per pass",
                        self.cells[j as usize].id
                    ));
                }
            }
        }
        let mut actors = HashSet::new();
        for id in &self.terrain_supports {
            if id.is_empty() || id.len() > 128 || !actors.insert(id) {
                return Err("Invalid terrain support: select each terrain actor once".into());
            }
        }
        for b in &self.bindings {
            if b.actor.is_empty()
                || b.actor.len() > 128
                || !actors.insert(&b.actor)
                || !ids.contains(&b.cell)
                || b.full <= 0
                || b.travel_mm.iter().any(|v| v.unsigned_abs() > 100_000)
                || !matches!(
                    b.property.as_str(),
                    "water"
                        | "heat"
                        | "temperature"
                        | "latent"
                        | "supplied"
                        | "removed"
                        | "supported"
                        | "first_wet"
                        | "wet"
                        | "hot"
                        | "stress"
                        | "failed"
                        | "capacity"
                        | "changed"
                        | "open"
                        | "moved"
                        | "topology"
                )
            {
                return Err("Invalid drive: choose one actor per drive, a known cell and property, positive full value and up to 100 metres per axis".into());
            }
        }
        Ok(())
    }
    pub fn carried(&self) -> Option<(usize, &CellSpec)> {
        if self.carried_cell.is_empty() {
            return None;
        }
        self.cells
            .iter()
            .enumerate()
            .find(|(_, c)| c.id == self.carried_cell)
    }
    pub fn validate_clock(
        &self,
        project: &crate::project::Project,
        clock: &crate::living::spec::Clock,
    ) -> Result<(), String> {
        if self.bindings.is_empty() && self.checkpoint_plugin.is_empty() {
            return Ok(());
        }
        if clock.away || clock.policy != crate::living::spec::TimePolicy::Play {
            return Err("Materials need live physics: use Play time and turn off time away".into());
        }
        let rate = project.scenes.first().map_or(0., |s| s.world.fixed_rate);
        if !rate.is_finite()
            || rate <= 0.
            || project.scenes.iter().any(|s| s.world.fixed_rate != rate)
        {
            return Err(
                "Materials need one physics clock: set the same positive fixed rate in every scene"
                    .into(),
            );
        }
        let milli = crate::living::spec::Clock::fixed_millihertz(rate);
        let minimum = 1_000_000u64.div_ceil(milli) as u32;
        if clock.tick_millis < minimum {
            return Err(format!(
                "Materials need a fixed step per tick: set the Living interval to at least {minimum} ms"
            ));
        }
        Ok(())
    }
    pub fn validate_project(&self, project: &crate::project::Project) -> Result<(), String> {
        self.validate()?;
        if !self.checkpoint_plugin.is_empty()
            && (project.scenes.len() != 1
                || project.scenes[0].world.mode != crate::scene::Mode::ThreeD
                || !project
                    .plugin_resources
                    .iter()
                    .any(|p| p.plugin == self.checkpoint_plugin))
        {
            return Err("Shared material save needs one 3D scene: add the checkpoint plugin's world resource or clear its id".into());
        }
        let unique = |id: &str| {
            let mut matches = project.scenes.iter().flat_map(|s| {
                s.actors
                    .iter()
                    .filter(move |a| a.id == id)
                    .map(move |a| (s, a))
            });
            let first = matches.next()?;
            matches.next().is_none().then_some(first)
        };
        for id in &self.terrain_supports {
            let Some((scene, actor)) = unique(id) else {
                return Err(format!(
                    "Unknown or duplicate terrain support {id}: select a unique scene terrain"
                ));
            };
            if scene.world.mode != crate::scene::Mode::ThreeD
                || actor.parent().is_some()
                || actor.persists()
                || actor.physics().body != crate::scene::BodyKind::None
                || actor.components.character_controller().is_some()
                || actor.components.character_motor().is_some()
                || actor.components.rigidbody().is_some()
                || actor.components.colliders().next().is_some()
                || actor.components.count("Terrain") != 1
                || actor.components.terrain().is_none_or(|t| !t.collision)
            {
                return Err(format!(
                    "Invalid terrain support on {}: choose a scene-local unparented 3D terrain with collision on and no other body or colliders",
                    actor.name
                ));
            }
        }
        for b in &self.bindings {
            let Some((scene, actor)) = unique(&b.actor) else {
                return Err(format!(
                    "Unknown or duplicate driven actor {}: select a unique scene actor",
                    b.actor
                ));
            };
            if actor.parent().is_some()
                || actor.persists()
                || actor.components.terrain().is_some()
                || (actor.components.colliders().next().is_some()
                    && actor.components.rigidbody().is_none())
                || actor.components.character_controller().is_some()
                || actor.components.character_motor().is_some()
                || !matches!(
                    actor.physics().body,
                    crate::scene::BodyKind::None | crate::scene::BodyKind::Kinematic
                )
                || scene.world.mode != crate::scene::Mode::ThreeD
                || actor
                    .components
                    .rigidbody()
                    .is_some_and(|r| r.body_type != crate::physics::spec::BodyType::Kinematic)
            {
                return Err(format!(
                    "Unsupported drive on {}: choose a unique scene-local 3D decoration or kinematic body without terrain",
                    actor.name
                ));
            }
        }
        Ok(())
    }
    fn identity(&self) -> [u8; 32] {
        let mut stream = std::io::BufWriter::new(Sha256::new());
        serde_json::to_writer(&mut stream, self).expect("integer material recipe");
        stream
            .into_inner()
            .expect("in-memory digest")
            .finalize()
            .into()
    }
}
