//! A playable LAN guest draws its own installed plugins from host-authored records.
use super::{
    Applied, Engine, Rc, RefCell, WorldPlugins, applied, apply, end, records_for, services,
};
use blockloom_net::game::{Region, Snapshot};
use std::collections::BTreeMap;

#[derive(Default)]
pub(crate) struct Cursor {
    epoch: Option<u64>,
    seen: u64,
    accepted: Option<BTreeMap<String, Region>>,
}

impl Cursor {
    pub(crate) fn receive(
        &mut self,
        engine: &mut Engine,
        state: &Snapshot,
        sequence: u64,
    ) -> Result<(), String> {
        if state.scene != engine.project.active_scene().name {
            return Ok(());
        }
        if self.epoch.is_some_and(|epoch| epoch != state.epoch)
            || (self.accepted.is_some() && !engine.plugins.replica)
        {
            end(engine);
            *self = Self {
                epoch: Some(state.epoch),
                ..Self::default()
            };
        }
        self.epoch = Some(state.epoch);
        if sequence == self.seen {
            return Ok(());
        }
        self.seen = sequence;
        let regions = &state.regions;
        if regions
            .keys()
            .all(|key| key.starts_with(crate::tiles::replica::PREFIX))
        {
            if self.accepted.take().is_some() {
                end(engine);
            }
            return Ok(());
        }
        if self.accepted.as_ref() == Some(regions) {
            return Ok(());
        }
        let Some(calls) = crate::lan::sync_apply_calls(self.accepted.as_ref(), regions)? else {
            return Ok(());
        };
        let mut events = Vec::new();
        if !engine.plugins.replica {
            let mut local = engine.plugins.loadout.clone();
            local
                .plugins
                .retain(|p| calls.iter().any(|(id, _)| id == &p.id));
            local
                .kernels
                .retain(|k| local.plugins.iter().any(|p| p.id == k.plugin));
            local.shaders.clear();
            for plugin in &mut local.plugins {
                plugin.hooks.clear();
            }
            if let Some((id, _)) = calls
                .iter()
                .find(|(id, _)| !local.plugins.iter().any(|p| &p.id == id))
            {
                return Err(format!(
                    "Missing local plugin {id}: join with the host's game build"
                ));
            }
            let mut world = WorldPlugins::load_with(&local, &services(engine, true));
            events.extend(world.start(&|id| {
                let mut args = records_for(engine, id, true);
                args["replica"] = true.into();
                args
            }));
            engine.plugins.world = Some(Rc::new(RefCell::new(world)));
            engine.plugins.replica = true;
        }
        let Some(world) = engine.plugins.world.clone() else {
            return Err("Missing guest world: rejoin with the host's game build".into());
        };
        let mut world = world.borrow_mut();
        for (plugin, args) in calls {
            let (_, out) = world.act_with_answer(&plugin, "sync.apply", &args)?;
            events.extend(out);
        }
        events.extend(world.drain());
        drop(world);
        let batch = applied(events);
        if let Some(message) = batch.iter().find_map(|event| match event {
            Applied::Error(why) => Some(why),
            _ => None,
        }) {
            return Err(message.clone());
        }
        apply(engine, batch);
        self.accepted = Some(regions.clone());
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn install_test_world(engine: &mut Engine, mut world: WorldPlugins) {
    let started = world.start(&|id| {
        let mut args = records_for(engine, id, true);
        args["replica"] = true.into();
        args
    });
    engine.plugins.world = Some(Rc::new(RefCell::new(world)));
    engine.plugins.replica = true;
    apply(engine, applied(started));
}
