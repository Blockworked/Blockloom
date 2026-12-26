//! Replicate complete, revisioned sections. A malformed batch changes nothing.
mod members;
mod poses;
use crate::{World, grid, serde_json_from, ticks, water};
use blockloom_plugin_sdk::{Value, json};
pub(crate) use members::Tracker;
use std::collections::BTreeMap;

impl World {
    pub(super) fn sync_identity(&self) -> Value {
        let mut value = json!({"settings":self.settings.identity(),"worldgen":self.worldgen_id(),"seed":self.seed,
            "preset":self.sync.preset,"generation":self.sync.generation,
            "revision":self.sync.revision,"restored":self.sync.restored,"pages":self.sync.sections.len(),
            "clock":self.grid.sync_clock(),"members":self.sync.members.stamps(),"blocks":self.settings.blocks});
        if self.registry.has_solids() {
            value["solids"] = self.registry.solid_dictionary();
        }
        value
    }

    /// The sections edited since `since` in `generation` (all of them for
    /// another generation), as a host sends them to guests.
    pub(super) fn sync_sections(&mut self, since: u64, generation: Option<u64>) -> Value {
        if self.sync.restored && self.sync.sections.is_empty() {
            self.grid.mark_saved_sections();
        }
        let edited = self.grid.take_edited();
        if members::sample(self) || !edited.is_empty() {
            self.sync.revision += 1;
            for chunk in edited {
                self.sync.sections.insert(chunk, self.sync.revision);
            }
        }
        let since = if generation == Some(self.sync.generation) {
            since
        } else {
            0
        };
        let mut sections: Vec<Value> = self
            .sync
            .sections
            .iter()
            .filter(|(_, r)| **r > since)
            .map(|(c, r)| {
                json!({"key":format!("section/{}/{}/{}", c[0], c[1], c[2]),"revision":r,
                    "data":self.grid.section_record(*c)})
            })
            .collect();
        self.sync.members.append(self, since, &mut sections);
        json!({"atomic":true,"generation":self.sync.generation,"revision":self.sync.revision,
            "identity":self.sync_identity(),"sections":sections})
    }

    fn replica_base(&self, preset: &str, seed: i64, restored: bool) -> Result<grid::Grid, String> {
        let mut initial = World::new(&self.settings)?;
        initial.graph = self.graph.clone();
        // Finite checkpoints contain their actual pages, including holes in generated terrain.
        if !restored || self.settings.streamed {
            initial.generate(preset, seed)?;
        }
        if self.settings.streamed {
            for page in self.grid.loaded_pages() {
                initial.grid.load_page(page);
            }
        } else {
            initial.grid.mark_all_dirty();
        }
        Ok(initial.grid)
    }

    pub(super) fn sync_apply(&mut self, args: &Value) -> Result<Vec<Value>, String> {
        let identity = &args["identity"];
        let bad = || "Invalid voxel sync identity: request a fresh host snapshot".to_owned();
        self.registry.check_solids(&identity["solids"])?;
        if identity["settings"] != self.settings.identity() {
            return Err(
                "The host's voxel world has different settings: open the same project".into(),
            );
        }
        if identity["worldgen"] != self.worldgen_id() {
            return Err("The host uses a different worldgen graph: open the same project".into());
        }
        if identity["blocks"] != json!(self.settings.blocks) {
            return Err(
                "The host uses a different palette: install the same block definitions".into(),
            );
        }
        let generation = identity["generation"]
            .as_u64()
            .filter(|&g| g > 0)
            .ok_or_else(bad)?;
        let revision = identity["revision"].as_u64().ok_or_else(bad)?;
        let seed = identity["seed"].as_i64().ok_or_else(bad)?;
        let preset = identity["preset"].as_str().ok_or_else(bad)?;
        let restored = identity["restored"].as_bool().ok_or_else(bad)?;
        let clock: grid::GridClock =
            serde_json_from(identity["clock"].clone()).map_err(|_| bad())?;
        let fresh = args["reset"].as_bool().unwrap_or(false);
        let current = self.sync.replica.filter(|_| !fresh);
        if current
            .is_some_and(|g| generation < g || generation == g && revision < self.sync.revision)
        {
            return Ok(Vec::new());
        }
        let reset = current != Some(generation);
        if !reset
            && (seed != self.seed || preset != self.sync.preset || self.sync.restored != restored)
        {
            return Err(bad());
        }
        let mut records = Vec::new();
        let mut updates = BTreeMap::new();
        for entry in args["sections"].as_array().ok_or_else(bad)? {
            if matches!(entry["key"].as_str(), Some("members" | "poses")) {
                continue;
            }
            let stamp = entry["revision"]
                .as_u64()
                .filter(|&v| v > 0 && v <= revision)
                .ok_or_else(bad)?;
            let data: grid::SectionRecord = serde_json_from(entry["data"].clone())
                .map_err(|e| format!("Invalid synced section ({e}): request a new snapshot"))?;
            let [x, y, z] = data.chunk;
            if entry["key"] != format!("section/{x}/{y}/{z}")
                || updates.insert(data.chunk, stamp).is_some()
            {
                return Err("Invalid section address: send one matching key per section".into());
            }
            if !reset
                && self
                    .sync
                    .sections
                    .get(&data.chunk)
                    .is_some_and(|&v| v >= stamp)
            {
                continue;
            }
            records.push(data);
        }
        if !reset && revision == self.sync.revision && records.is_empty() {
            return Ok(Vec::new());
        }
        let known = if reset { 0 } else { self.sync.sections.len() };
        let added = updates
            .keys()
            .filter(|c| reset || !self.sync.sections.contains_key(*c))
            .count();
        if identity["pages"].as_u64() != Some((known + added) as u64) {
            return Err("Incomplete terrain snapshot: wait for all host sections".into());
        }
        let update = members::Update::prepare(self, args, reset, revision)?;
        let levels = water::Levels::new(&self.registry);
        let mut baseline = reset
            .then(|| self.replica_base(preset, seed, restored))
            .transpose()?;
        let grid = baseline.as_mut().unwrap_or(&mut self.grid);
        grid.apply_sections(&records, self.palette.len(), Some(&levels), Some(clock))?;
        grid.take_edited();
        if let Some(base) = baseline {
            self.grid = base;
            self.seed = seed;
            self.ticks = ticks::Ticks::default();
            self.entities.clear();
            self.reset_lod_meshes();
            self.cull_reset = true;
            self.pending.extend(&self.visible);
            self.partial.clear();
            self.sync.sections.clear();
            self.sync.replica = Some(generation);
            self.preview = true;
            self.sync.restored = restored;
            self.sync.preset = preset.into();
        }
        self.sync.revision = revision;
        for (key, stamp) in updates {
            let v = self.sync.sections.entry(key).or_default();
            *v = (*v).max(stamp);
        }
        let mut effects = update.install(self);
        effects.extend(self.flush());
        Ok(effects)
    }
}
