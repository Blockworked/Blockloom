//! Local block slots use numbers. Bind to this call's fixed pose and revision.

use super::*;

fn integer(args: &Value, key: &str) -> Result<i32, Error> {
    args[key]
        .as_f64()
        .filter(|n| n.fract() == 0. && n.abs() <= 1e9)
        .map(|n| n as i32)
        .ok_or_else(|| {
            Error::bad_argument(format!("Invalid {key}: use a whole number up to a billion"))
        })
}

fn owner(args: &Value) -> &str {
    args["owner"].as_str().unwrap_or_default()
}

pub(crate) fn lift(world: &mut World, host: &Host, args: &Value) -> Result<Value, Error> {
    let i = |key| integer(args, key);
    let a = [i("x1")?, i("y1")?, i("z1")?];
    let b = [i("x2")?, i("y2")?, i("z2")?];
    let spec = Spec {
        owner: owner(args).into(),
        cell: [i("x")?, i("y")?, i("z")?],
        capacity: u32::try_from(i("capacity")?).map_err(|_| invalid())?,
        grams_per_unit: u32::try_from(i("grams_per_unit")?).map_err(|_| invalid())?,
    };
    crate::assembly::assemble_tank(world, host, a, b, owner(args), spec)
}

pub(crate) fn exchange(world: &mut World, host: &Host, args: &Value) -> Result<Value, Error> {
    let (body, _) = carrier(world, owner(args))?;
    let amount = integer(args, "amount")?;
    let sequence = crate::member_number(args, "sequence", "tank sequence")?;
    let mut request = json!({"owner":owner(args),"sequence":sequence,"amount":amount,
        "id":body.id,"expected":body.version(world),"expected_pose":body.pose_stamp()});
    let v = crate::triple(args, ["vx", "vy", "vz"])?;
    if amount > 0 {
        request["velocity"] = json!(v);
    } else if v != [0.; 3] {
        return Err(Error::bad_argument(
            "Drain speed follows the bearing: set all three inlet speeds to zero",
        ));
    }
    transfer(world, host, &request)
}

pub(crate) fn read(world: &World, args: &Value) -> Result<Value, Error> {
    let (body, tank) = carrier(world, owner(args))?;
    let value = match args["field"].as_str().unwrap_or_default() {
        "ready" => u64::from(tank.ready().is_ok()),
        "assembly" => body.id,
        "stored" => u64::from(tank.stored()),
        "remaining" => u64::from(tank.spec.capacity - tank.stored()),
        "sequence" => tank.revision(),
        _ => {
            return Err(Error::bad_argument(
                "Unknown tank field: choose ready, assembly, stored, remaining or sequence",
            ));
        }
    };
    Ok(json!({"value":value}))
}
