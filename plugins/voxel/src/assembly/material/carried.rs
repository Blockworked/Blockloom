//! A field owns these drops. The member holds only the installed mechanical projection.
use super::*;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Store {
    owner: String,
    capacity: u32,
    grams_per_unit: u32,
}

fn mismatch() -> Error {
    Error::bad_argument(
        "Carried water differs from its body: restore the matching field, owner, capacity and grams per drop",
    )
}

pub(crate) fn binding(args: &Value) -> Result<Option<Store>, Error> {
    let Some(raw) = args.get("carried") else {
        return Ok(None);
    };
    let store: Store = crate::serde_json_from(raw.clone()).map_err(|_| mismatch())?;
    crate::pilot::check_name(&store.owner, "carried cell")?;
    if !(1..=1_000_000_000).contains(&(u64::from(store.capacity) * u64::from(store.grams_per_unit)))
    {
        return Err(mismatch());
    }
    Ok(Some(store))
}

pub(super) fn bound(world: &World, owner: &str) -> bool {
    world.carried.as_ref().is_some_and(|c| c.owner == owner)
}

pub(crate) fn check_spec(world: &World, spec: &Spec) -> Result<bool, Error> {
    let Some(c) = world.carried.as_ref().filter(|c| c.owner == spec.owner) else {
        return Ok(false);
    };
    if !world.shared_save || c.capacity != spec.capacity || c.grams_per_unit != spec.grams_per_unit
    {
        return Err(mismatch());
    }
    Ok(true)
}

pub(crate) fn verify(
    world: &World,
    assemblies: &BTreeMap<u64, Assembly>,
    args: &Value,
) -> Result<(), Error> {
    let Some(store) = &world.carried else {
        return Ok(());
    };
    let mut found = assemblies
        .values()
        .filter_map(|a| a.tank.as_deref())
        .filter(|t| t.spec.owner == store.owner);
    let tank = found.next().ok_or_else(mismatch)?;
    let tick = args["field_tick"].as_u64().ok_or_else(mismatch)?;
    if found.next().is_some()
        || !check_spec(world, &tank.spec)?
        || args["carried_water"] != tank.stored()
        || tank
            .receipt
            .as_ref()
            .is_some_and(|r| r.command.field_tick.is_none_or(|t| t > tick))
    {
        return Err(mismatch());
    }
    Ok(())
}

pub(crate) fn stage(world: &mut World, host: &Host, args: &Value) -> Result<Value, Error> {
    let c = world.carried.as_ref().ok_or_else(mismatch)?;
    let change = &args["change"];
    if !world.shared_save
        || world.preview
        || world.sync.replica.is_some()
        || world.material_session.is_none()
        || args["session"] != json!(world.material_session)
        || change["owner"] != c.owner
        || change["capacity"] != c.capacity
        || change["grams_per_unit"] != c.grams_per_unit
    {
        return Err(mismatch());
    }
    let tick = change["tick"]
        .as_u64()
        .filter(|&n| n > 0)
        .ok_or_else(mismatch)?;
    let after = change["after"]
        .as_u64()
        .filter(|&n| n <= u64::from(c.capacity))
        .ok_or_else(mismatch)?;
    let Ok((body, tank)) = carrier(world, &c.owner) else {
        return Ok(json!({"waiting":true}));
    };
    let at = support(host)?;
    if body.solver_tick != at || at == 0 || !tank.installed {
        return Ok(json!({"waiting":true}));
    }
    if change["before"] != tank.stored()
        || !check_spec(world, &tank.spec)?
        || tank
            .receipt
            .as_ref()
            .is_some_and(|r| r.command.field_tick.is_none_or(|t| t >= tick))
    {
        return Err(mismatch());
    }
    let sequence = tank.revision();
    let amount = after as i64 - i64::from(tank.stored());
    let command = Command {
        owner: c.owner.clone(),
        sequence,
        field_tick: Some(tick),
        amount,
        velocity: (amount > 0).then_some([0.; 3]),
    };
    let mut next = Box::new(tank.clone());
    let mut response = next.prepare(body, world, command)?;
    response["sequence"] = json!(sequence);
    response["tick"] = json!(at);
    response["member"] = json!(body.id);
    let id = body.id;
    world.assemblies.get_mut(&id).unwrap().tank = Some(next);
    Ok(response)
}

pub(crate) fn readback(world: &World, host: &Host) -> Result<Value, Error> {
    let c = world.carried.as_ref().ok_or_else(mismatch)?;
    let (body, tank) = carrier(world, &c.owner)?;
    tank.ready()?;
    if body.solver_tick != support(host)? {
        return Err(waiting());
    }
    Ok(
        json!({"session":world.material_session, "tick":body.solver_tick, "member":body.id,
        "receipt":tank.receipt,"stored":tank.stored(),"revision":tank.revision()}),
    )
}
