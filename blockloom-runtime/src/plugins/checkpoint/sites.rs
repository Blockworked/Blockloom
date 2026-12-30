//! Only the two supported, installed positions can supply a site observation.
use super::*;
use blockloom_core::living::World;

impl Binding {
    pub(crate) fn sites(&self, engine: &Engine, world: &World) -> Result<Option<u32>, String> {
        let Some(field) = &world.spec().materials else {
            return Ok(None);
        };
        if field.sites.is_empty() {
            return Ok(None);
        }
        let status = crate::mesh_installation::query(&self.plugin, &json!({"material":true}))?;
        if status["session"] != json!(self.session) || status["ordinary_frame"] != true {
            return Err(stale());
        }
        let host = engine.plugins.world.as_ref().ok_or_else(unavailable)?;
        let mut host = host.borrow_mut();
        let mut generation = None;
        let mut mask = 0;
        for (i, site) in field.sites.iter().enumerate() {
            let mut observed = false;
            for moved in [false, true] {
                let args = if moved {
                    json!({"from":site.to,"to":site.from,"before":site.after,"after":site.before})
                } else {
                    json!({"from":site.from,"to":site.to,"before":site.before,"after":site.after})
                };
                let (reply, effects) =
                    host.act_with_answer(&self.plugin, "material_probe", &args)?;
                if !effects.is_empty() {
                    return Err(unavailable());
                }
                if reply["status"] != "ready" {
                    continue;
                }
                let cut = &reply["cut"];
                let version = (
                    cut["generation"].as_u64().ok_or_else(stale)?,
                    cut["revision"].as_u64().ok_or_else(stale)?,
                );
                if cut["change"] != args
                    || cut["session"] != status["session"]
                    || cut["epoch"] != status["epoch"]
                    || cut["fixed_tick"] != status["tick"]
                    || cut["fixed_tick"].as_u64().is_none_or(|t| t == 0)
                    || cut["installed"].as_array().is_none_or(Vec::is_empty)
                    || generation.replace(version).is_some_and(|v| v != version)
                {
                    return Err(stale());
                }
                observed = true;
                mask |= u32::from(moved) << i;
                break;
            }
            if !observed {
                return Err(format!(
                    "Terrain site {} is unavailable: wait for installation or restore one supported position with the other clear",
                    site.cell
                ));
            }
        }
        Ok(Some(mask))
    }
}
