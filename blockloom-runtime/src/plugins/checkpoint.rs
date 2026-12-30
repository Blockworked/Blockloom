//! One versioned plugin participates in the field's explicit save.
use super::*;
use blockloom_core::living::checkpoint::Participant;
use blockloom_plugin_api::loadout::CodeRuntime;
mod cargo;
mod sites;

pub(crate) struct Binding {
    plugin: String,
    owner: [u8; 32],
    session: [u8; 16],
    pending: Option<cargo::Pending>,
}

fn unavailable() -> String {
    "Shared save provider unavailable: run the project with its linked engine plugin".into()
}

fn stale() -> String {
    "Shared save belongs to a different world: restore its plugin, settings, fixed rate and save slot".into()
}

fn binding(engine: &Engine, plugin: &str) -> Result<Binding, String> {
    if engine.plugins.replica || engine.plugins.start_error.is_some() {
        return Err(unavailable());
    }
    let mut found = engine
        .plugins
        .loadout
        .plugins
        .iter()
        .filter(|p| p.id == plugin);
    let CodeRuntime::Linked(module) = &found.next().ok_or_else(unavailable)?.runtime else {
        return Err(unavailable());
    };
    if found.next().is_some() || module.hash.is_empty() || module.plugin != plugin {
        return Err(unavailable());
    }
    let project = &engine.project;
    let owner = Participant::owner(&(
        &project.id,
        &project.active_scene().id,
        &engine.save_branch,
        &engine.save_slot,
        project.world.fixed_rate.to_bits(),
        &module.plugin,
        &module.hash,
        records_for(engine, plugin, false),
    ))?;
    let status = crate::mesh_installation::query(plugin, &json!({"material":true}))?;
    if status["ordinary_frame"] != true {
        return Err(
            "Unsupported shared save: use an ordinary 3D scene without linked rooms".into(),
        );
    }
    let session = serde_json::from_value(status["session"].clone()).map_err(|_| unavailable())?;
    Ok(Binding {
        plugin: plugin.into(),
        owner,
        session,
        pending: None,
    })
}

impl Binding {
    pub(crate) fn start(
        engine: &mut Engine,
        plugin: &str,
        saved: Option<&Participant>,
        world: &blockloom_core::living::World,
    ) -> Result<Self, String> {
        let this = binding(engine, plugin)?;
        let host = engine.plugins.world.clone().ok_or_else(unavailable)?;
        let mut host = host.borrow_mut();
        let ready = host.query(plugin, "material.checkpoint", &json!({"version":1}))?;
        if ready["version"] != 1
            || ready["carried"] != records_for(engine, plugin, false)["carried"]
        {
            return Err(unavailable());
        }
        if let Some(p) = saved {
            if p.owner != this.owner || p.plugin != plugin {
                return Err(stale());
            }
            let state: Value = serde_json::from_str(&p.payload).map_err(|_| stale())?;
            let mut request = cargo::checkpoint(world)?;
            request["state"] = state;
            let (answer, outcomes) = host.act_with_answer(plugin, "world.restore", &request)?;
            let effects = applied(outcomes);
            if let Some(why) = effect_error(&effects) {
                return Err(why.into());
            }
            if answer["version"] != 1 {
                return Err(stale());
            }
            host.forget_reads();
            drop(host);
            apply(engine, effects);
            // Initial meshes and restored replacements must reach the same solve in order.
            engine.plugins.mass_pending = true;
        }
        Ok(this)
    }

    pub(crate) fn snapshot(
        &self,
        engine: &Engine,
        world: &mut blockloom_core::living::World,
        owed: u64,
    ) -> Result<blockloom_core::living::world::Saved, String> {
        let live = binding(engine, &self.plugin)?;
        if live.owner != self.owner || live.session != self.session {
            return Err(stale());
        }
        let status = crate::mesh_installation::query(&self.plugin, &json!({"material":true}))?;
        let tick = status["tick"]
            .as_u64()
            .filter(|t| *t > 0)
            .ok_or_else(unavailable)?;
        if self.pending.is_some()
            || status["pending"] != false
            || !world.settled()
            || engine.rebuild
            || !engine.plugins.meshes.is_empty()
            || !engine.plugins.joints.is_empty()
        {
            return Err(
                "Shared save has pending work: wait for the next settled fixed step".into(),
            );
        }
        if let Some(mask) = self.sites(engine, world)?
            && world.materials().is_none_or(|f| f.site_mask() != mask)
        {
            return Err("Terrain changed since the last interval: wait until the field observes it before saving".into());
        }
        let host = engine.plugins.world.as_ref().ok_or_else(unavailable)?;
        let mut host = host.borrow_mut();
        if host.running_jobs() != 0 {
            return Err("A plugin is still working: wait until its jobs have finished".into());
        }
        let (value, outcomes) =
            host.act_with_answer(&self.plugin, "world.save", &cargo::checkpoint(world)?)?;
        if value["version"] != 1
            || value["fixed_tick"] != tick
            || value["state"].is_null()
            || !outcomes.is_empty()
        {
            return Err(
                "Incomplete plugin snapshot: wait for a settled provider on the current tick"
                    .into(),
            );
        }
        world.save_with_plugin(
            &self.plugin,
            self.owner,
            tick,
            owed,
            value["state"].to_string(),
        )
    }
}
