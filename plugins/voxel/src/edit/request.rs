//! Decode the block inputs and re-pick from the original ray at admission.

use super::{Failure, Value, World, plan::Op};
use blockloom_plugin_sdk::serde_json;

fn input(v: Value) -> Result<Value, Failure> {
    if let Value::String(text) = v {
        if text.len() > 524288 {
            return Err(Failure::large());
        }
        return serde_json::from_str(&text).map_err(|e| {
            Failure::invalid(format!("Invalid edit JSON ({e}): pass a complete request"))
        });
    }
    Ok(v)
}

pub(super) fn batch(world: &World, mut args: Value) -> Result<Vec<Op>, Failure> {
    if !args["expected"].is_null() {
        let v = &args["expected"];
        if v["revision"].as_u64() != Some(world.grid.revision())
            || v["generation"].as_u64() != Some(world.lod_generation)
            || (!v["epoch"].is_null() && v["epoch"].as_u64() != Some(world.coverage.epoch))
        {
            return Err(Failure {
                status: "stale",
                cell: None,
                reason: "World changed: refresh the edit preview".into(),
            });
        }
    }
    let list = input(
        args.get_mut("ops")
            .map(Value::take)
            .ok_or_else(|| Failure::invalid("Missing operations: supply an ops array"))?,
    )?;
    serde_json::from_value(list).map_err(|e| {
        Failure::invalid(format!(
            "Unknown edit ({e}): supply a list of supported operations"
        ))
    })
}

pub(super) fn surface(
    world: &mut World,
    args: &Value,
    check: impl FnMut(&Value) -> Option<Value>,
) -> Result<Vec<Op>, Failure> {
    let pick = input(args["pick"].clone())?;
    if pick["status"] != "hit" || pick["hit"] != true {
        let status = match pick["status"].as_str() {
            Some("empty") => "empty",
            Some("not_ready") => "not_ready",
            Some("unloaded") => "unloaded",
            Some("missing") => "missing",
            _ => "rejected",
        };
        return Err(Failure {
            status,
            cell: None,
            reason: "No usable surface: pick a loaded surface again".into(),
        });
    }
    let from = super::super::parse_cell_array(&pick["cell"]).map_err(Failure::invalid)?;
    let hit = world
        .surface_pick(&pick["request"], check)
        .map_err(|_| Failure::invalid("Invalid pick: use the surface reporter"))?;
    if hit["status"] == "unloaded" {
        return Err(Failure::unloaded(from));
    }
    if hit["status"] == "not_ready" {
        return Err(Failure::at(
            "not_ready",
            from,
            "Collision is pending: wait for fixed physics",
        ));
    }
    if hit["status"] != "hit"
        || [
            "version",
            "space",
            "assembly",
            "cell",
            "part",
            "material",
            "kind",
            "fluid",
            "placement_cell",
            "subcell",
            "shape",
        ]
        .iter()
        .any(|&k| hit[k] != pick[k])
    {
        return Err(Failure::stale(from));
    }
    if hit["space"] != "world" {
        return Err(Failure::at(
            "rejected",
            from,
            "Moving surface: choose an assembly edit in local coordinates",
        ));
    }
    let placement = || {
        super::super::parse_cell_array(&hit["placement_cell"]).map_err(|_| {
            Failure::at(
                "no_placement_face",
                from,
                "Inset or slope: choose a cell boundary",
            )
        })
    };
    let material = args["material"].clone();
    let chip = || -> Result<[[u8; 3]; 2], Failure> {
        let sub: [u8; 3] = serde_json::from_value(hit["subcell"].clone())
            .map_err(|_| Failure::invalid("No subcell here: choose a solid face"))?;
        Ok([sub, sub.map(|v| v + 1)])
    };
    let op = match args["action"].as_str() {
        Some("remove") => {
            if let Some(part) = hit["part"].as_u64() {
                Op::Unembed { cell: from, part }
            } else {
                Op::Remove { cell: from }
            }
        }
        Some("chip") if hit["kind"] == "solid" => Op::Chip {
            cell: from,
            region: chip()?,
        },
        Some("place") => Op::Place {
            cell: placement()?,
            material,
        },
        Some("source") => Op::Source {
            cell: placement()?,
            material,
        },
        Some("drain") if hit["fluid"]["source"] == true => Op::Drain {
            cell: from,
            source: hit["fluid"]["source_id"].as_u64(),
        },
        _ => {
            return Err(Failure::invalid(
                "Action does not match the target: choose remove, chip, place, source or drain",
            ));
        }
    };
    Ok(vec![op])
}
