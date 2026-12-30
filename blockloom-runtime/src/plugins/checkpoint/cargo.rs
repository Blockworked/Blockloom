//! Publish a carried interval only after both the provider and the solver confirm it.
use super::*;
use blockloom_core::living::{World as LivingWorld, checkpoint::CargoChange};
use blockloom_plugin_api::mesh::MeshMass;

pub(super) struct Pending {
    change: CargoChange,
    member: u64,
    sequence: u64,
    generation: u64,
    prior_kg: f64,
    mass: MeshMass,
}

fn check_delta(change: &CargoChange, before: f64, after: f64) -> Result<(), String> {
    let delta = f64::from(change.after) - f64::from(change.before);
    let kg = delta * f64::from(change.grams_per_unit) / 1000.;
    let rounding = 4. * f64::from(f32::EPSILON) * before.max(after);
    if kg.abs() <= rounding || (after - before - kg).abs() > rounding {
        return Err("Moving load has an incorrect or unresolved mass change: check grams per drop and use a larger transfer relative to the assembly".into());
    }
    Ok(())
}

fn invalid() -> String {
    "The installed body does not match its proposed load: reopen the last settled save".into()
}

// Use the same scalar writes as the checkpoint. The first transfer can otherwise
// fault in a cold struct serializer on the fixed-step thread.
fn carry_message(session: &[u8; 16], change: &CargoChange) -> Value {
    let CargoChange {
        owner,
        tick,
        site_mask,
        before,
        after,
        capacity,
        grams_per_unit,
    } = change;
    json!({"session": session, "change": {
        "owner": owner, "tick": *tick, "site_mask": *site_mask,
        "before": *before, "after": *after, "capacity": *capacity,
        "grams_per_unit": *grams_per_unit
    }})
}

pub(super) fn checkpoint(world: &LivingWorld) -> Result<Value, String> {
    let mut args = json!({"material_checkpoint":1});
    if let Some((_, cell)) = world.spec().materials.as_ref().and_then(|m| m.carried()) {
        args["carried_water"] = json!(world.material_value(&cell.id, "water")?);
        args["field_tick"] = json!(world.tick());
    }
    Ok(args)
}

impl Binding {
    pub(crate) fn staged(&self) -> Option<&CargoChange> {
        self.pending.as_ref().map(|p| &p.change)
    }

    pub(crate) fn stage(&mut self, engine: &mut Engine, change: CargoChange) -> Result<(), String> {
        if self.pending.is_some() {
            return Err(invalid());
        }
        let status = crate::mesh_installation::query(&self.plugin, &json!({"material":true}))?;
        if status["session"] != json!(self.session) || status["ordinary_frame"] != true {
            return Err(stale());
        }
        let host = engine.plugins.world.clone().ok_or_else(unavailable)?;
        let mut host = host.borrow_mut();
        let (answer, outcomes) = host.act_with_answer(
            &self.plugin,
            "material.carry",
            &carry_message(&self.session, &change),
        )?;
        host.forget_reads();
        drop(host);
        if answer["waiting"] == true && outcomes.is_empty() {
            return Ok(());
        }
        let effects = applied(outcomes);
        if let Some(why) = effect_error(&effects) {
            return Err(why.into());
        }
        let [Applied::MeshMass { plugin, mass }] = effects.as_slice() else {
            return Err(invalid());
        };
        let member = answer["member"]
            .as_u64()
            .filter(|&v| v != 0)
            .ok_or_else(invalid)?;
        let sequence = answer["sequence"]
            .as_u64()
            .filter(|&v| v != 0)
            .ok_or_else(invalid)?;
        if plugin != &self.plugin
            || answer["pending"] != true
            || mass.after_tick == 0
            || answer["tick"] != mass.after_tick
            || status["tick"] != mass.after_tick
            || sequence.checked_add(1) != Some(mass.material_revision)
        {
            return Err(invalid());
        }
        mass.check()?;
        let (generation, prior_kg) =
            crate::mesh_installation::installed_mass(&self.plugin, mass, sequence)
                .ok_or_else(invalid)?;
        check_delta(&change, prior_kg, mass.mass.into())?;
        self.pending = Some(Pending {
            change,
            member,
            sequence,
            generation,
            prior_kg,
            mass: mass.clone(),
        });
        apply(engine, effects);
        Ok(())
    }

    pub(crate) fn readback(
        &mut self,
        engine: &Engine,
        world: &std::sync::Mutex<LivingWorld>,
    ) -> Result<(), String> {
        let Some(p) = self.pending.as_ref() else {
            return Ok(());
        };
        let status = crate::mesh_installation::query(&self.plugin, &json!({"material":true}))?;
        if status["session"] != json!(self.session) || status["ordinary_frame"] != true {
            return Err(invalid());
        }
        let shape = crate::mesh_installation::query(
            &self.plugin,
            &json!({
                "material":true,"group":p.mass.name,"epoch":status["epoch"],"count":1,
                "incarnation":p.mass.incarnation,"revision":p.mass.shape_revision,
            }),
        )?;
        let host = engine.plugins.world.as_ref().ok_or_else(unavailable)?;
        let mut host = host.borrow_mut();
        let (answer, effects) = host
            .act_with_answer(&self.plugin, "material.readback", &json!({}))
            .map_err(|why| format!("{} ({why})", invalid()))?;
        host.forget_reads();
        drop(host);
        let r = &answer["receipt"];
        let c = &r["command"];
        let delta = i64::from(p.change.after) - i64::from(p.change.before);
        let tick = status["tick"].as_u64().ok_or_else(invalid)?;
        if !effects.is_empty()
            || shape["ready"] != true
            || shape["ordinary_frame"] != true
            || shape["tick"] != tick
            || tick <= p.mass.after_tick
            || shape["material_revision"] != p.mass.material_revision
            || p.generation == 0
            || shape["collider_generation"] != p.generation
            || r["collider_generation"] != shape["collider_generation"]
            || answer["session"] != status["session"]
            || answer["tick"] != tick
            || answer["member"] != p.member
            || answer["stored"] != p.change.after
            || answer["revision"] != p.mass.material_revision
            || r["assembly"] != p.member
            || r["epoch"] != status["epoch"]
            || r["incarnation"] != p.mass.incarnation
            || r["shape_revision"] != p.mass.shape_revision
            || r["accepted_tick"] != tick
            || r["tick"] != p.mass.after_tick
            || r["stored"] != p.change.after
            || c["amount"] != delta
            || c["owner"] != p.change.owner
            || c["field_tick"] != p.change.tick
            || c["sequence"] != p.sequence
        {
            return Err(invalid());
        }
        let (_, kg) = crate::mesh_installation::installed_mass(
            &self.plugin,
            &p.mass,
            p.mass.material_revision,
        )
        .ok_or_else(invalid)?;
        check_delta(&p.change, p.prior_kg, kg)?;
        let mut world = crate::living::lock(world);
        if self.sites(engine, &world)?.unwrap_or_default() != p.change.site_mask {
            return Err(invalid());
        }
        world.accept_cargo(&p.change)?;
        self.pending = None;
        Ok(())
    }
}

#[test]
fn material_carry_preserves_the_typed_wire_format_in_both_directions() {
    let session = [255; 16];
    for (before, after) in [(0, 3200), (3200, 0)] {
        let change = CargoChange {
            owner: "port-1".into(),
            tick: (1 << 53) + 1,
            site_mask: 5,
            before,
            after,
            capacity: 5000,
            grams_per_unit: 10_000,
        };
        let actual = carry_message(&session, &change);
        assert_eq!(actual, json!({"session": session, "change": change}));
        assert_eq!(
            serde_json::from_value::<CargoChange>(actual["change"].clone()).unwrap(),
            change
        );
    }
}

#[test]
fn material_mass_delta_requires_resolvable_signed_kilograms() {
    let mut change = CargoChange {
        owner: "hold".into(),
        tick: 1,
        site_mask: 0,
        before: 1,
        after: 3,
        capacity: 3,
        grams_per_unit: 250,
    };
    check_delta(&change, 16000., 16000.5009).unwrap();
    for after in [16000., 15999.5, 16000.0005, 16500.] {
        assert!(check_delta(&change, 16000., after).is_err());
    }
    change.grams_per_unit = 1;
    assert!(check_delta(&change, 16000., 16000.002).is_err());
    change.grams_per_unit = 250;
    change.after = 0;
    check_delta(&change, 16000., 15999.75).unwrap();
}
