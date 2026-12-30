//! Capture after solver readback. The disk ticket, not the request, advances saved_tick.
use super::*;
use blockloom_core::living::checkpoint::Participant;

pub(super) struct Save {
    #[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
    binding: crate::plugins::checkpoint::Binding,
    requested: bool,
    writing: Option<(u64, i64)>,
    pub saved_tick: Option<i64>,
}

impl Living {
    pub(crate) fn staged_drive(&self) -> Option<&blockloom_core::living::checkpoint::CargoChange> {
        #[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
        {
            self.open.as_ref()?.shared.as_ref()?.binding.staged()
        }
        #[cfg(not(all(feature = "plugins", not(target_arch = "wasm32"))))]
        None
    }
}

impl Save {
    pub(super) fn sites(
        &self,
        engine: &Engine,
        world: &LivingWorld,
    ) -> Result<Option<u32>, String> {
        #[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
        return self.binding.sites(engine, world);
        #[cfg(not(all(feature = "plugins", not(target_arch = "wasm32"))))]
        {
            let _ = (engine, world);
            Ok(None)
        }
    }

    pub fn request(&mut self) {
        if self.writing.is_some() {
            report(
                "",
                "Shared save is still writing: wait until saving is zero",
            );
            return;
        }
        self.requested = true;
        sense::update(|s| {
            s.saving = true;
            s.save_error.clear();
        });
    }
}

pub(super) fn configured(engine: &Engine) -> bool {
    engine
        .project
        .living
        .materials
        .as_ref()
        .is_some_and(|f| !f.checkpoint_plugin.is_empty())
}

pub(super) fn slot_conflict(living: &mut Living, engine: &mut Engine) {
    const WHY: &str = "Shared save slot changed during Play: choose Shared save slot in Finite materials before pressing Play";
    living.close();
    engine.plugins.start_error = Some(WHY.into());
    engine.running = false;
    report("", WHY);
}

pub(super) fn begin(
    engine: &mut Engine,
    world: &LivingWorld,
    reopening: bool,
    participant: Option<&Participant>,
) -> Result<Option<Save>, String> {
    if !configured(engine) {
        return Ok(None);
    }
    #[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
    {
        let spec = &engine.project.living;
        let field = spec.materials.as_ref().unwrap();
        field.validate_project(&engine.project)?;
        field.validate_clock(&engine.project, &spec.clock)?;
        if spec.saves != SavePolicy::Asked || participant.is_some() != reopening {
            return Err(
                "Incomplete shared save: use explicit saves and restore both owners".into(),
            );
        }
        let plugin = field.checkpoint_plugin.clone();
        let binding =
            crate::plugins::checkpoint::Binding::start(engine, &plugin, participant, world)?;
        Ok(Some(Save {
            binding,
            requested: false,
            writing: None,
            saved_tick: reopening.then_some(world.tick()),
        }))
    }
    #[cfg(not(all(feature = "plugins", not(target_arch = "wasm32"))))]
    {
        let _ = (world, reopening, participant);
        Err("Shared saves need a native provider: use a desktop player with engine plugins".into())
    }
}

#[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
pub(super) fn stage(
    open: &mut Open,
    engine: &mut Engine,
    profiler: Option<&mut crate::profile::Profiler>,
) -> Result<(), String> {
    if let Some(shared) = &mut open.shared {
        let change = lock(&open.world).pending_cargo().cloned();
        if let Some(change) = change {
            crate::profile::Profiler::mass_step(profiler, false, || {
                shared.binding.stage(engine, change)
            })?;
        }
    }
    Ok(())
}

#[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
pub(super) fn abort(engine: &mut Engine, why: String) {
    engine.plugins.start_error = Some(why.clone());
    engine.running = false;
    failed(why);
}

pub(super) fn finish(
    mut living: ResMut<Living>,
    engine: NonSendMut<Engine>,
    profiler: Option<ResMut<crate::profile::Profiler>>,
) {
    if !engine.running || !living.current(&engine) {
        return;
    }
    let Some(open) = &mut living.open else { return };
    let Some(shared) = &mut open.shared else {
        return;
    };
    #[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
    {
        let mut engine = engine;
        if shared.binding.staged().is_some() {
            let mut profiler = profiler;
            if let Err(why) =
                crate::profile::Profiler::mass_step(profiler.as_deref_mut(), true, || {
                    shared.binding.readback(&engine, &open.world)
                })
            {
                abort(&mut engine, why);
                return;
            }
        }
        if let Some((ticket, tick)) = shared.writing {
            if open.kept.busy() {
                return;
            }
            shared.writing = None;
            if open.kept.written() == ticket {
                shared.saved_tick = Some(tick);
                sense::update(|s| {
                    s.saved_tick = Some(tick);
                    s.saving = false;
                });
            } else {
                failed(open.kept.trouble());
            }
        }
        if std::mem::take(&mut shared.requested) {
            let mut world = lock(&open.world);
            let copy = shared.binding.snapshot(&engine, &mut world, open.owed);
            match copy.and_then(|save| open.kept.shared(save)) {
                Ok(ticket) => shared.writing = Some((ticket, world.tick())),
                Err(why) => failed(why),
            }
        }
    }
    #[cfg(not(all(feature = "plugins", not(target_arch = "wasm32"))))]
    let _ = (shared, profiler);
}

#[cfg(all(feature = "plugins", not(target_arch = "wasm32")))]
fn failed(why: String) {
    report("", &why);
    sense::update(|s| {
        s.saving = false;
        s.save_error = why;
    });
}
