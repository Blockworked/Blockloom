//! Preview authored terrain in a fresh player, without loading a player's save.
mod picture;

use super::*;

fn cell(value: &Value) -> Result<Cell, Failure> {
    let bad = || Failure::invalid("Invalid coordinate: enter three whole cell coordinates");
    let parts = value.as_array().filter(|v| v.len() == 3).ok_or_else(bad)?;
    let mut result = [0; 3];
    for (d, v) in result.iter_mut().zip(parts) {
        *d = placement::number(v).ok_or_else(bad)?;
    }
    Ok(result)
}

fn span(from: Cell, to: Cell) -> Result<Cell, Failure> {
    if (0..3).any(|a| to[a] < from[a] || to[a].abs_diff(from[a]) >= 256) {
        return Err(Failure::invalid(
            "Invalid extent: start at the lower corner and keep each side within 256 cells",
        ));
    }
    let size = [0, 1, 2].map(|a| to[a] - from[a] + 1);
    volume(size)?;
    Ok(size)
}

fn load(world: &mut World, low: Cell, high: Cell) -> Result<(), Failure> {
    span(low, high)?;
    for corner in [low, high] {
        if !world.grid.contains(corner) {
            return Err(Failure::at(
                "outside",
                corner,
                "Selection outside the world: move it inside the world bounds",
            ));
        }
    }
    if world.settings.streamed {
        let range = |a: usize| low[a].div_euclid(grid::SECTION)..=high[a].div_euclid(grid::SECTION);
        for x in range(0) {
            for y in range(1) {
                for z in range(2) {
                    world.grid.load_page([x, y, z]);
                }
            }
        }
    }
    Ok(())
}

fn take(world: &mut World, args: &Value) -> Result<Value, Failure> {
    let from = cell(&args["from"])?;
    let to = cell(&args["to"])?;
    let pivot = cell(&args["pivot"])?;
    let mut clear = Vec::new();
    if args["opening"] == true {
        let start = cell(&args["opening_from"])?;
        let end = cell(&args["opening_to"])?;
        span(start, end)?;
        for x in start[0]..=end[0] {
            for y in start[1]..=end[1] {
                for z in start[2]..=end[2] {
                    clear.push([x, y, z]);
                }
            }
        }
    }
    let leave = args["leave"]
        .as_array()
        .into_iter()
        .flatten()
        .map(cell)
        .collect::<Result<Vec<_>, _>>()?;
    load(world, from, to)?;
    let stamp = capture(
        world,
        Selection {
            from,
            to,
            pivot,
            clear,
            leave,
        },
    )?;
    let mut marks = BTreeMap::new();
    for p in &stamp.place {
        marks.insert(
            p.at,
            outline::Mark {
                clear: false,
                destructive: false,
            },
        );
    }
    for &at in &stamp.clear {
        marks.insert(
            at,
            outline::Mark {
                clear: true,
                destructive: false,
            },
        );
    }
    let (picture, view) = picture::draw([0; 3], stamp.size, &marks, false);
    let mut text = serde_json::to_string_pretty(&stamp).map_err(|_| small())?;
    if text.len() > MAX_BYTES {
        text = serde_json::to_string(&stamp).map_err(|_| small())?;
    }
    if text.len() > MAX_BYTES {
        return Err(small());
    }
    let summary = format!(
        "Place {}, clear {}, leave {}. {view}",
        stamp.place.len(),
        stamp.clear.len(),
        volume(stamp.size)? - marks.len()
    );
    Ok(json!({"summary":summary,"picture":picture,"output":text}))
}

fn lines(world: &mut World, prepared: &placement::Prepared) -> Result<Vec<String>, Failure> {
    let mut lines = Vec::new();
    for (&at, delta) in &prepared.plan.cells {
        let [x, y, z] = at;
        let target = &delta.after.data;
        let bad = || {
            Failure::at(
                "rejected",
                at,
                "This state cannot be saved as an edit line: use a unique short state name without spaces or place the stamp in Play",
            )
        };
        let material = match target.block {
            0 => "air".to_owned(),
            id => state_name(world.registry.get(id).ok_or_else(bad)?),
        };
        if material.chars().any(char::is_whitespace)
            || world.material_id(&json!(material)).ok() != Some(target.block)
        {
            return Err(bad());
        }
        let shape = target.shape.map(grid::override_name);
        let line = if world.settings.streamed && !target.authored {
            // A shape-only change on generated stone keeps the inherited material.
            format!(
                "shape {x} {y} {z} {}",
                shape.as_deref().unwrap_or("default")
            )
        } else {
            let suffix = shape.map_or_else(String::new, |s| format!(" {s}"));
            format!("override {x} {y} {z} {material}{suffix}")
        };
        // The exact saved lines must reconstruct the proposed state on this authored world.
        if line.len() > 120 || world.apply_edit(&line).is_err() || world.grid.capture(at) != *target
        {
            return Err(bad());
        }
        lines.push(line);
    }
    if lines.len() + world.settings.edits.len() > 4096 {
        return Err(Failure::invalid(
            "Too many saved edits: convert existing edits to a world file or use a smaller stamp",
        ));
    }
    Ok(lines)
}

fn plan(
    world: &mut World,
    args: &Value,
    read: impl FnOnce(&str) -> Result<String, String>,
) -> Result<Value, Failure> {
    let [x, y, z] = cell(&args["pivot"])?;
    let request = placement::Request::read(json!({"stamp":args["file"],"x":x,"y":y,"z":z,
        "turns":args["turns"],"mode":args["mode"]}))?;
    let path = args["file"].as_str().unwrap_or_default();
    let (stamp, text) = placement::asset(path, read)?;
    let n = volume(stamp.size)?;
    if !inside(stamp.pivot, stamp.size) {
        return Err(Failure::invalid(
            "Invalid pivot: choose a point inside the stamp",
        ));
    }
    let a = request.at(&stamp, [0; 3])?;
    let b = request.at(&stamp, stamp.size.map(|n| n - 1))?;
    let low = [0, 1, 2].map(|i| a[i].min(b[i]));
    let high = [0, 1, 2].map(|i| a[i].max(b[i]));
    let size = span(low, high)?;
    load(world, low, high)?;
    let prepared = placement::prepare_loaded(world, request, stamp, Some(text))?;
    let blocked = prepared.blocked.is_some();
    let count = |key: &str| prepared.report["counts"][key].as_u64().unwrap_or_default();
    let (picture, view) = picture::draw(low, size, &prepared.marks, blocked);
    let (output, action) = if let Some(at) = prepared.blocked {
        (
            Value::Null,
            format!("Blocked at {at:?}: move the stamp or choose replace."),
        )
    } else if prepared.plan.cells.is_empty() {
        (Value::Null, "These cells already match.".into())
    } else {
        (
            json!(lines(world, &prepared)?),
            format!(
                "Change {} cells, including {} replacements.",
                count("changed"),
                count("destructive")
            ),
        )
    };
    let summary = format!(
        "Place {}, clear {}, leave {}. {action} {view}",
        count("place"),
        count("clear"),
        n - prepared.marks.len()
    );
    let revision = blockloom_worldgen::revision(&prepared.report.to_string());
    Ok(
        json!({"summary":summary,"picture":picture,"output":output,"revision":format!("{revision:016x}")}),
    )
}

impl World {
    pub(crate) fn stamp_editor(
        &mut self,
        op: &str,
        args: &Value,
        read: impl FnOnce(&str) -> Result<String, String>,
    ) -> Result<Value, String> {
        self.preview = true;
        self.can_edit()
            .and_then(|_| {
                if op == "editor.capture_stamp" {
                    take(self, args)
                } else {
                    plan(self, args, read)
                }
            })
            .map_err(|failure| match failure.cell {
                Some(at) => format!("Cell {at:?}. {}", failure.reason),
                None => failure.reason,
            })
    }
}
