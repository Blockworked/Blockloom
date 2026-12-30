//! Map the pivot and declared facings, then submit one ordinary terrain stroke.
use super::*;
use crate::Shape;

#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Strict,
    Replace,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    stamp: Value,
    x: i32,
    y: i32,
    z: i32,
    #[serde(default)]
    turns: u8,
    #[serde(default)]
    mode: Mode,
}

pub(super) fn number(v: &Value) -> Option<i32> {
    let n = v.as_f64()?;
    (n.fract() == 0. && (i32::MIN as f64..=i32::MAX as f64).contains(&n)).then_some(n as i32)
}

impl Request {
    pub(super) fn read(mut args: Value) -> Result<Self, Failure> {
        // Numeric block inputs can arrive as whole-valued floats.
        for key in ["x", "y", "z", "turns"] {
            if let Some(n) = number(&args[key]) {
                args[key] = json!(n);
            }
        }
        let request: Self = serde_json::from_value(args).map_err(|why| {
            Failure::invalid(format!(
                "Invalid stamp placement ({why}): choose integer coordinates, 0 to 3 turns and strict or replace"
            ))
        })?;
        if request.turns > 3 {
            return Err(Failure::invalid(
                "Invalid stamp rotation: use 0 to 3 quarter turns",
            ));
        }
        Ok(request)
    }

    pub(super) fn at(&self, stamp: &Stamp, local: Cell) -> Result<Cell, Failure> {
        if !inside(local, stamp.size) {
            return Err(Failure::at(
                "outside",
                local,
                "Point outside stamp: keep the local coordinates inside its size",
            ));
        }
        let offset = [0, 1, 2].map(|a| local[a] - stamp.pivot[a]);
        let delta = blockloom_worldgen::turn_cell(offset, i32::from(self.turns));
        let mut target = [self.x, self.y, self.z];
        for a in 0..3 {
            target[a] = target[a].checked_add(delta[a]).ok_or_else(|| {
                Failure::invalid("Stamp position overflows: move the pivot inside the world")
            })?;
        }
        Ok(target)
    }
}

fn rotate(
    world: &World,
    at: Cell,
    id: Block,
    shape: Option<&str>,
    turns: i32,
) -> Result<(Block, Option<Shape>), Failure> {
    let def = ordinary(world, at, id)?;
    let explicit = if let Some(s) = shape {
        let parsed = grid::parse_override(s)
            .ok()
            .flatten()
            .filter(|v| grid::override_name(*v) == s)
            .ok_or_else(|| {
                Failure::at(
                    "rejected",
                    at,
                    "Unknown shape override: use the saved stock name or omit shape",
                )
            })?;
        Some(parsed.yawed(turns))
    } else {
        None
    };
    if turns == 0 {
        return Ok((id, explicit));
    }
    let unbound = || {
        Failure::at(
            "rejected",
            at,
            format!(
                "{} has no matching turn: use the original angle or define every solid facing",
                def.name
            ),
        )
    };
    if matches!(def.model, BlockModel::Solid(_)) {
        let turned = world
            .registry
            .turned_solid(id, turns)
            .map_err(|_| unbound())?;
        ordinary(world, at, turned)?;
        return Ok((turned, explicit));
    }
    if !def.state.is_empty()
        || def
            .textures
            .keys()
            .any(|k| matches!(k.as_str(), "north" | "west" | "east" | "south"))
    {
        return Err(unbound());
    }
    // A stateless stair or ramp uses a stock shape override after turning.
    let rotated = match def.model {
        BlockModel::Shape(s) if s != s.yawed(turns) => Some(s.yawed(turns)),
        _ => None,
    };
    Ok((id, explicit.or(rotated)))
}

type Target = (Block, Option<Shape>);

fn targets(
    world: &World,
    stamp: &Stamp,
    request: &Request,
) -> Result<(usize, BTreeMap<Cell, Target>), Failure> {
    let n = volume(stamp.size)?;
    if stamp.version != VERSION || !inside(stamp.pivot, stamp.size) {
        return Err(Failure::invalid(
            "Unsupported stamp or pivot: use version 1 with the pivot inside its size",
        ));
    }
    let used = stamp.place.len() + stamp.clear.len();
    if used == 0 || used > n {
        return Err(Failure::invalid(
            "Wrong cell count: include one or more distinct cells inside the stamp",
        ));
    }
    let ids = world
        .registry
        .resolve_palette(&stamp.palette)
        .map_err(Failure::invalid)?;
    let mut slots = BTreeSet::new();
    let mut cells = BTreeMap::new();
    let mut add = |at, target| {
        if cells.insert(at, target).is_some() {
            return Err(Failure::at(
                "rejected",
                at,
                "Duplicate stamp target: place or clear each cell once",
            ));
        }
        Ok(())
    };
    for p in &stamp.place {
        let at = request.at(stamp, p.at)?;
        slots.insert(p.slot);
        let &id = ids.get(&p.slot).ok_or_else(|| {
            Failure::at(
                "missing",
                at,
                format!(
                    "Missing stamp slot {}: restore the state dictionary",
                    p.slot
                ),
            )
        })?;
        add(
            at,
            rotate(world, at, id, p.shape.as_deref(), i32::from(request.turns))?,
        )?;
    }
    if ids.len() != slots.len() {
        return Err(Failure::invalid(
            "Unused stamp slots: include only states the stamp places",
        ));
    }
    for &local in &stamp.clear {
        add(request.at(stamp, local)?, (0, None))?;
    }
    Ok((n - used, cells))
}

pub(super) struct Prepared {
    pub report: Value,
    pub plan: Plan,
    pub blocked: Option<Cell>,
    pub marks: BTreeMap<Cell, outline::Mark>,
}

pub(super) fn info(report: Value) -> Value {
    let status = report["status"].as_str().unwrap_or("rejected");
    let reason = report["reason"].as_str().unwrap_or_default();
    let count = |key: &str| report["counts"][key].as_u64().unwrap_or(0);
    let summary = if report["counts"].is_object() {
        let summary = format!(
            "Place {}, clear {}, leave {}.",
            count("place"),
            count("clear"),
            count("leave")
        );
        if count("conflicts") > 0 {
            format!("{summary} Conflicts {}.", count("conflicts"))
        } else {
            format!("{summary} Replacements {}.", count("destructive"))
        }
    } else {
        reason.to_owned()
    };
    let writes: Vec<_> = report["writes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            let cell = &w["cell"];
            let destructive = w["changed"] == true && w["before"] != 0;
            json!({"x":cell[0],"y":cell[1],"z":cell[2],"action":w["action"],
            "state":w["state"],"shape":w["shape"].as_str().unwrap_or(""),"changed":w["changed"],
            "destructive":destructive,"conflict":destructive && status == "occupied"})
        })
        .collect();
    json!({"value":{"status":status,"reason":reason,"summary":summary,
        "place":count("place"),"clear":count("clear"),"leave":count("leave"),
        "changed":count("changed"),"destructive":count("destructive"),"conflicts":count("conflicts"),
        "writes":writes}})
}

pub(super) fn asset(
    path: &str,
    read: impl FnOnce(&str) -> Result<String, String>,
) -> Result<(Stamp, String), Failure> {
    if !path.starts_with("assets/")
        || !path.ends_with(".blockstamp")
        || path.len() > 4096
        || path.contains('\\')
        || path.split('/').any(|s| matches!(s, "" | "." | ".."))
    {
        return Err(Failure::invalid(
            "Invalid stamp path: select a .blockstamp under assets/",
        ));
    }
    let text = read(path).map_err(|why| {
        Failure::invalid(format!(
            "Stamp unavailable ({why}): restore the file and preview again"
        ))
    })?;
    if text.len() > MAX_BYTES {
        return Err(small());
    }
    let stamp = decode(Value::String(text.clone()))?;

    Ok((stamp, text))
}

/// Graph pages store block IDs. Resolve the same offsets and states as a manual stroke.
pub(crate) fn prefab_stamp(
    world: &World,
    path: &str,
    read: impl FnOnce(&str) -> Result<String, String>,
) -> Result<crate::graphgen::prefab::Prefab, String> {
    let (stamp, text) = asset(path, read).map_err(|e| e.reason)?;
    let cells = |turns| {
        let request = Request {
            stamp: Value::Null,
            x: 0,
            y: 0,
            z: 0,
            turns,
            mode: Mode::Replace,
        };
        let (_, placed) = targets(world, &stamp, &request).map_err(|e| e.reason)?;
        placed.into_iter().map(|(at,(block,shape))| {
            if shape.is_some() {
                Err(format!("Shape override at offset {at:?}: use a named solid state for generated terrain"))
            } else {
                Ok((at, block))
            }
        }).collect::<Result<Vec<_>,String>>()
    };
    let base = cells(0)?;
    let palette = world
        .registry
        .describe_palette(base.iter().map(|&(_, id)| (id, id)))?;
    let lo = stamp.pivot.map(|n| -n);
    let hi = [0, 1, 2].map(|i| lo[i] + stamp.size[i] - 1);
    crate::graphgen::prefab::Prefab::stamp(path, text, lo, hi, base, [1, 2, 3].map(cells), &palette)
}

pub(super) fn prepare(
    world: &World,
    mut request: Request,
    read: impl FnOnce(&str) -> Result<String, String>,
) -> Result<Prepared, Failure> {
    let (stamp, asset): (Stamp, _) =
        if let Some(path) = request.stamp.as_str().filter(|s| s.starts_with("assets/")) {
            let (stamp, text) = asset(path, read)?;
            (stamp, Some(text))
        } else {
            let stamp: Stamp = decode(request.stamp.take())?;
            request.stamp = json!(stamp);
            (stamp, None)
        };
    prepare_loaded(world, request, stamp, asset)
}

pub(super) fn prepare_loaded(
    world: &World,
    mut request: Request,
    stamp: Stamp,
    asset: Option<String>,
) -> Result<Prepared, Failure> {
    let (leave, cells) = targets(world, &stamp, &request)?;
    let mut ops = Vec::with_capacity(cells.len());
    let mut before = BTreeMap::new();
    for (&cell, &(id, shape)) in &cells {
        let old = available(world, cell)?;
        before.insert(cell, old.block);
        ops.push(plan::Op::Set {
            cell,
            material: json!(id),
        });
        if let Some(s) = shape {
            ops.push(plan::Op::Shape {
                cell,
                shape: grid::override_name(s),
            });
        }
    }
    let plan = plan::prepare(world, None, ops)?;
    plan.check(world, true)?;
    if !world.ticks.can_install(&plan.ticks) {
        return Err(Failure::busy());
    }
    let mut destructive = Vec::new();
    let mut marks = BTreeMap::new();
    let mut writes = Vec::with_capacity(cells.len());
    for (&cell, &(id, shape)) in &cells {
        let changed = plan.cells.contains_key(&cell);
        let old = before[&cell];
        if changed && old != 0 {
            destructive.push(cell);
        }
        let state = world
            .registry
            .get(id)
            .map_or_else(|| "air".to_owned(), state_name);
        marks.insert(
            cell,
            outline::Mark {
                clear: id == 0,
                destructive: changed && old != 0,
            },
        );
        writes.push(json!({"cell":cell,"action":if id==0{"clear"}else{"place"},
            "before":old,"material":id,"state":state,"shape":shape.map(grid::override_name),"changed":changed}));
    }
    let blocked = destructive
        .first()
        .copied()
        .filter(|_| request.mode == Mode::Strict);
    let conflicts = if blocked.is_some() {
        destructive.len()
    } else {
        0
    };
    // Even a symmetric stamp can yield identical writes for two different intentions.
    request.stamp.sort_all_objects();
    let intent = blockloom_worldgen::revision(
        &serde_json::to_string(&(&request, &asset)).map_err(|_| small())?,
    );
    let mut report = json!({"status":if blocked.is_some(){"occupied"}else if plan.cells.is_empty(){"no_change"}else{"ready"},
        "request":request, "asset":asset, "writes":writes, "destructive":destructive,
        "counts":{"place":stamp.place.len(),"clear":stamp.clear.len(),"leave":leave,
            "changed":plan.cells.len(),"destructive":destructive.len(),"conflicts":conflicts},
        "bounds":plan.bounds,"tiles":plan.tiles,
        "expected":{"generation":world.lod_generation,"revision":world.grid.revision(),"epoch":world.coverage.epoch,
            "intent":format!("{intent:016x}")}});
    if let Some(cell) = blocked {
        report["cell"] = json!(cell);
        report["reason"] = json!("Occupied stamp cells: move the stamp or preview with replace");
    }
    if report.to_string().len() > 524288 {
        return Err(small());
    }
    Ok(Prepared {
        report,
        plan,
        blocked,
        marks,
    })
}
