//! Decode the block inputs and re-pick from the original ray at admission.

use super::{Failure, Value, World, plan::Op};
use blockloom_plugin_sdk::serde_json;

pub(super) fn input(v: Value) -> Result<Value, Failure> {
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

pub(super) fn batch(world: &World, mut args: Value) -> Result<(Option<u64>, Vec<Op>), Failure> {
    let owner =
        match args.get("assembly") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_u64().filter(|&id| id > 0).ok_or_else(|| {
                Failure::invalid("Invalid assembly: choose a positive member ID")
            })?),
        };
    if let Some(id) = owner {
        if !world.assemblies.contains_key(&id) {
            return Err(Failure {
                status: "missing",
                cell: None,
                reason: "Assembly is gone: choose an existing member".into(),
            });
        }
        if args["expected"].is_null() {
            return Err(Failure::invalid(
                "Member edits need a version: pass the assembly version as expected",
            ));
        }
        crate::assembly::validate_expected(world, Some(id), &args).map_err(|e| Failure {
            status: "stale",
            cell: None,
            reason: e.to_string(),
        })?;
    } else if !args["expected"].is_null() {
        let v = &args["expected"];
        if !v["assembly"].is_null()
            || v["revision"].as_u64() != Some(world.grid.revision())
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
    serde_json::from_value(list)
        .map(|ops| (owner, ops))
        .map_err(|e| {
            Failure::invalid(format!(
                "Unknown edit ({e}): supply a list of supported operations"
            ))
        })
}

fn wait_for(hit: &Value) -> String {
    match hit["display"]["status"].as_str() {
        Some("unavailable" | "unsupported") => {
            "No display readback: run native solid CPU terrain or omit the display check"
        }
        None | Some("ready") => "Collision is pending: wait for fixed physics",
        _ => "Surface upload is pending: repeat the pick after the next frame",
    }
    .into()
}

pub(super) fn placement(hit: &Value, from: super::Cell) -> Result<super::Cell, Failure> {
    super::super::parse_cell_array(&hit["placement_cell"]).map_err(|_| {
        Failure::at(
            "no_placement_face",
            from,
            "Inset or slope: choose a cell boundary",
        )
    })
}

pub(super) fn chip(hit: &Value) -> Result<[[u8; 3]; 2], Failure> {
    let sub: [u8; 3] = serde_json::from_value(hit["subcell"].clone())
        .map_err(|_| Failure::invalid("No subcell here: choose a solid face"))?;
    Ok([sub, sub.map(|v| v + 1)])
}

pub(super) fn surface(
    world: &mut World,
    stroke: bool,
    args: &Value,
    check: impl FnMut(&Value) -> Option<Value>,
) -> Result<(Option<u64>, Vec<Op>), Failure> {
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
            reason: if status == "not_ready" {
                wait_for(&pick)
            } else {
                "No usable surface: pick a loaded surface again".into()
            },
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
        return Err(Failure::at("not_ready", from, wait_for(&hit)));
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
    let owner = hit["assembly"].as_u64();
    if owner.is_some() && hit["pose"] != pick["pose"] {
        return Err(Failure::stale(from));
    }
    if let Some(rule) = args.get("rule") {
        if stroke
            || args.as_object().is_some_and(|fields| {
                fields
                    .keys()
                    .any(|k| !matches!(k.as_str(), "pick" | "rule" | "actor"))
            })
        {
            return Err(Failure::invalid(
                "Conflicting edits: pass a surface pick and a rule alone",
            ));
        }
        return super::rule::commands(world, from, &hit, rule).map(|ops| (None, ops));
    }
    if stroke {
        let Some(id) = owner else {
            return Err(Failure::at(
                "rejected",
                from,
                "No moving surface: pick an assembly for a local stroke",
            ));
        };
        return batch(
            world,
            blockloom_plugin_sdk::json!({"assembly":id,"expected":hit["version"],"ops":args["ops"]}),
        );
    }
    let material = args["material"].clone();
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
            region: chip(&hit)?,
        },
        Some("place") => Op::Place {
            cell: placement(&hit, from)?,
            material,
        },
        Some("source") => Op::Source {
            cell: placement(&hit, from)?,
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
    Ok((owner, vec![op]))
}
