//! A reusable selection records local coordinates, explicit holes and a state dictionary.
mod editor;
mod outline;
mod placement;
pub(crate) use outline::Outline;
pub(crate) use placement::prefab_stamp;

use super::{Cell, Failure, Plan, Value, World, json, plan, request};
use crate::{
    grid::{self, Block},
    registry::BlockModel,
    solid::Dictionary,
};
use blockloom_plugin_sdk::serde_json;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const VERSION: u8 = 1;
const MAX_BYTES: usize = 131072;
// One block write and at most one shape write per cell.
const MAX_VOLUME: usize = 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    from: Cell,
    to: Cell,
    pivot: Cell,
    #[serde(default)]
    clear: Vec<Cell>,
    #[serde(default)]
    leave: Vec<Cell>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Piece {
    at: Cell,
    slot: Block,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    shape: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stamp {
    version: u8,
    size: Cell,
    pivot: Cell,
    palette: Dictionary,
    place: Vec<Piece>,
    #[serde(default)]
    clear: Vec<Cell>,
}

fn small() -> Failure {
    Failure::invalid(
        "Stamp too large: use at most 1024 cells, 256 per axis and 128 KiB of stamp data",
    )
}

fn volume(size: Cell) -> Result<usize, Failure> {
    if size.iter().any(|v| !(1..=256).contains(v)) {
        return Err(small());
    }
    let n = size.into_iter().product::<i32>() as usize;
    if n > MAX_VOLUME {
        return Err(small());
    }
    Ok(n)
}

fn inside(at: Cell, size: Cell) -> bool {
    (0..3).all(|a| (0..size[a]).contains(&at[a]))
}

fn available(world: &World, at: Cell) -> Result<grid::patch::Payload, Failure> {
    if !world.grid.contains(at) {
        return Err(Failure::at(
            "outside",
            at,
            "Outside the world: move the selection inside its bounds",
        ));
    }
    if !world.grid.resident_at(at) {
        return Err(Failure::unloaded(at));
    }
    let data = world.grid.capture(at);
    if data.density.is_some()
        || data.contents.is_some()
        || data.source.is_some()
        || data.color.is_some()
        || world.entities.peek(at).is_some()
        || world.ticks.due_at(at).is_some()
        || world.ticks.spout(at).is_some()
    {
        return Err(Failure::at(
            "protected",
            at,
            "Cell carries extra data or a scheduled tick: leave it out of the stamp",
        ));
    }
    if data.block != 0 {
        ordinary(world, at, data.block)?;
    }
    Ok(data)
}

fn ordinary(world: &World, at: Cell, id: Block) -> Result<&crate::registry::BlockDef, Failure> {
    let def = world.registry.get(id).ok_or_else(|| {
        Failure::at(
            "missing",
            at,
            format!("Unknown block {id}: restore its block definition"),
        )
    })?;
    if def.fluid.is_some() || def.entity.is_some() || matches!(def.model, BlockModel::Mesh { .. }) {
        return Err(Failure::at(
            "protected",
            at,
            format!(
                "{} has fluid, an entity or a mesh: choose an ordinary block or a solid",
                def.name
            ),
        ));
    }
    Ok(def)
}

// The default state's display name drops its properties. Stamps keep them.
fn state_name(def: &crate::registry::BlockDef) -> String {
    let mut state = def.state.clone();
    state.sort();
    crate::registry::state_name(&def.type_name, &state)
}

fn decode<T: for<'de> Deserialize<'de>>(v: Value) -> Result<T, Failure> {
    let text = match v {
        Value::String(text) => text,
        other => other.to_string(),
    };
    if text.len() > MAX_BYTES {
        return Err(small());
    }
    serde_json::from_str(&text).map_err(|why| {
        Failure::invalid(format!(
            "Invalid stamp data ({why}): check the selection or .blockstamp file"
        ))
    })
}

fn capture(world: &World, selection: Selection) -> Result<Stamp, Failure> {
    let Selection {
        from,
        to,
        pivot,
        clear,
        leave,
    } = selection;
    if (0..3).any(|a| to[a] < from[a] || to[a].abs_diff(from[a]) >= 256) {
        return Err(small());
    }
    let size = [0, 1, 2].map(|a| to[a] - from[a] + 1);
    let n = volume(size)?;
    let local = |c: Cell| -> Result<Cell, Failure> {
        if !(0..3).all(|a| (from[a]..=to[a]).contains(&c[a])) {
            return Err(Failure::at(
                "outside",
                c,
                "Point outside selection: keep the pivot and marked cells inside the box",
            ));
        }
        Ok([0, 1, 2].map(|a| c[a] - from[a]))
    };
    let pivot = local(pivot)?;
    if clear.len() + leave.len() > n {
        return Err(small());
    }
    let mut marks = BTreeMap::new();
    for (items, clear) in [(clear, true), (leave, false)] {
        for at in items {
            local(at)?;
            if marks.insert(at, clear).is_some() {
                return Err(Failure::at(
                    "rejected",
                    at,
                    "Duplicate mark: mark each cell at most once",
                ));
            }
        }
    }
    let mut ids = BTreeSet::new();
    let mut place = Vec::new();
    let mut clear = Vec::new();
    for x in from[0]..=to[0] {
        for y in from[1]..=to[1] {
            for z in from[2]..=to[2] {
                let cell = [x, y, z];
                let mark = marks.get(&cell).copied();
                if mark == Some(false) {
                    continue;
                }
                let data = available(world, cell)?;
                let at = local(cell)?;
                if mark == Some(true) {
                    if data.block != 0 {
                        return Err(Failure::at(
                            "occupied",
                            cell,
                            "Opening contains a block: mark only empty cells to clear",
                        ));
                    }
                    clear.push(at);
                } else if data.block != 0 {
                    ids.insert(data.block);
                    place.push(Piece {
                        at,
                        slot: data.block,
                        shape: data.shape.map(grid::override_name),
                    });
                }
            }
        }
    }
    if place.is_empty() && clear.is_empty() {
        return Err(Failure::invalid(
            "Empty selection: include a block or mark an opening",
        ));
    }
    let mut ids: Vec<_> = ids.into_iter().collect();
    ids.sort_by_cached_key(|&id| state_name(world.registry.get(id).expect("validated block")));
    let slots: BTreeMap<_, _> = ids
        .iter()
        .enumerate()
        .map(|(i, &id)| (id, (i + 1) as Block))
        .collect();
    for p in &mut place {
        p.slot = slots[&p.slot];
    }
    let palette = world
        .registry
        .describe_palette(slots.iter().map(|(&id, &slot)| (slot, id)))
        .map_err(Failure::invalid)?;
    Ok(Stamp {
        version: VERSION,
        size,
        pivot,
        palette,
        place,
        clear,
    })
}

fn stale() -> Failure {
    Failure {
        status: "stale",
        cell: None,
        reason: "Stamp, destination or world changed: preview the placement again".into(),
    }
}

fn recheck(
    world: &World,
    preview: Value,
    read: impl FnOnce(&str) -> Result<String, String>,
) -> Result<placement::Prepared, Failure> {
    world.can_edit()?;
    let mut expected = request::input(preview)?;
    if let Some(obj) = expected.as_object_mut() {
        obj.remove("value");
    }
    let version = &expected["expected"];
    if !version.is_object() {
        let why = expected["reason"]
            .as_str()
            .unwrap_or("Missing stamp preview: preview the placement first");
        return Err(Failure::invalid(why));
    }
    if version["generation"] != world.lod_generation
        || version["revision"] != world.grid.revision()
        || version["epoch"] != world.coverage.epoch
    {
        return Err(stale());
    }
    let request = placement::Request::read(expected["request"].clone())?;
    let fresh = placement::prepare(world, request, read)?;
    if fresh.report != expected {
        return Err(stale());
    }
    Ok(fresh)
}

fn admit(
    world: &World,
    preview: Value,
    read: impl FnOnce(&str) -> Result<String, String>,
) -> Result<Plan, Failure> {
    let fresh = recheck(world, preview, read)?;
    if let Some(cell) = fresh.blocked {
        return Err(Failure::at(
            "occupied",
            cell,
            "Occupied stamp cells: move the stamp or preview with replace",
        ));
    }
    Ok(fresh.plan)
}

impl World {
    pub(crate) fn stamp(
        &mut self,
        op: &str,
        mut args: Value,
        read: impl FnOnce(&str) -> Result<String, String>,
    ) -> Value {
        if op == "stamp_info" {
            let report = recheck(self, args["preview"].clone(), read)
                .map(|p| p.report)
                .unwrap_or_else(Failure::report);
            return placement::info(report);
        }
        if op == "show_stamp" {
            return self.show_stamp(args["preview"].clone(), read);
        }
        if op == "place_stamp" {
            return self.with_history(super::script_actor(&args), |history, world| {
                let preview = args.get_mut("preview").map(Value::take).unwrap_or_default();
                let plan = admit(world, preview, read)?;
                history.record(world, plan)
            });
        }
        let answer = self.can_edit().and_then(|_| {
            if op == "capture_stamp" {
                let selection = decode(args["selection"].clone())?;
                let stamp = capture(self, selection)?;
                let text = serde_json::to_string(&stamp).map_err(|_| small())?;
                if text.len() > MAX_BYTES {
                    return Err(small());
                }
                return Ok(json!({"status":"captured","value":text,"stamp":stamp}));
            }
            let request = placement::Request::read(args)?;
            let prepared = placement::prepare(self, request, read)?;
            Ok(prepared.report)
        });
        let mut result = answer.unwrap_or_else(Failure::report);
        if result["value"].is_null() {
            result.sort_all_objects();
            result["value"] = json!(result.to_string());
        }
        result
    }
}
