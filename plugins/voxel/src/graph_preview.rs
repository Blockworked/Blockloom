//! Overhead maps and vertical slices of a `.blockgen` draft for the editor,
//! sampled by the same grid code Play uses, so a preview and a fresh game
//! agree cell for cell. A preview never touches the world or its saves.

use crate::grid::{Block, Grid, SECTION};
use crate::{World, graphgen, worldgen};
use blockloom_plugin_sdk::serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// The most columns a map, or cells a slice, may hold in one answer.
pub const MAX_CELLS: i64 = 1 << 16;

fn int(args: &Value, key: &str, default: i32) -> Result<i32, String> {
    match &args[key] {
        Value::Null => Ok(default),
        v => v
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .ok_or_else(|| format!("{key} must be a whole number")),
    }
}

/// `#rrggbb` (sRGB) for a scene-linear color.
fn hex(color: [f32; 3]) -> String {
    let byte = |c: f32| {
        let s = if c <= 0.003_130_8 {
            c * 12.92
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (s.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(color[0]),
        byte(color[1]),
        byte(color[2])
    )
}

/// One preview of `text`, a draft of the world's graph: `view` is `map`
/// (the top cell of every column in `x0..x1` by `z0..z1`) or `slice` (the
/// cells of `x0..x1` by `y0..y1` at `z`). The answer carries the draft's
/// generator id and the caller's `token`, so a late answer to an older
/// draft can be told apart.
pub fn answer(world: &World, text: &str, args: &Value) -> Result<Value, String> {
    let seed = match &args["seed"] {
        Value::Null => world.seed,
        v => v.as_i64().ok_or("seed must be a whole number")?,
    };
    let registry = &world.registry;
    let graph = graphgen::parse(text, seed, &|name| registry.state_id(name))?;
    let (min, max) = (world.grid.min(), world.grid.max());
    graph
        .page(worldgen::seed32(seed), min.map(|m| m.div_euclid(SECTION)))
        .map_err(|e| format!("the graph can't make pages: {e}"))?;
    let generator = graph.generator_id();
    let mut grid = Grid::with_bounds(min, world.grid.size());
    grid.stream("graph", seed);
    grid.set_graph(std::sync::Arc::new(graph));

    let view = args["view"].as_str().unwrap_or("map");
    let x0 = int(args, "x0", min[0])?.max(min[0]);
    let x1 = int(args, "x1", max[0].min(min[0] + 256))?.min(max[0]);
    let mut answer = json!({
        "generator": format!("{generator:016x}"),
        "token": args["token"].clone(),
        "seed": seed,
        "view": view,
    });
    let mut used = BTreeSet::<Block>::new();
    match view {
        "map" => {
            let z0 = int(args, "z0", min[2])?.max(min[2]);
            let z1 = int(args, "z1", max[2].min(min[2] + 256))?.min(max[2]);
            let (w, d) = (i64::from(x1 - x0), i64::from(z1 - z0));
            if w <= 0 || d <= 0 || w * d > MAX_CELLS {
                return Err(format!(
                    "a map of {w} by {d} columns is empty, outside the world or too big: keep it under {MAX_CELLS} columns"
                ));
            }
            let mut heights = Vec::with_capacity((w * d) as usize);
            let mut blocks = Vec::with_capacity((w * d) as usize);
            for z in z0..z1 {
                for x in x0..x1 {
                    let top = grid.height_at(x, z);
                    let block = top.map_or(0, |y| grid.get([x, y, z]));
                    used.insert(block);
                    // Under the world's lowest cell where a column is empty.
                    heights.push(top.unwrap_or(min[1] - 1));
                    blocks.push(block);
                }
            }
            answer["origin"] = json!([x0, z0]);
            answer["width"] = w.into();
            answer["depth"] = d.into();
            answer["heights"] = json!(heights);
            answer["blocks"] = json!(blocks);
        }
        "slice" => {
            let z = int(args, "z", min[2])?;
            // The top 256 cells unless asked for others.
            let y1 = int(args, "y1", max[1])?.min(max[1]);
            let y0 = int(args, "y0", (y1 - 256).max(min[1]))?.max(min[1]);
            let (w, h) = (i64::from(x1 - x0), i64::from(y1 - y0));
            if w <= 0 || h <= 0 || w * h > MAX_CELLS || !(min[2]..max[2]).contains(&z) {
                return Err(format!(
                    "a slice of {w} by {h} cells at z {z} is empty, outside the world or too big: keep it under {MAX_CELLS} cells"
                ));
            }
            // Rows top down, as the editor draws them.
            let mut blocks = Vec::with_capacity((w * h) as usize);
            for y in (y0..y1).rev() {
                for x in x0..x1 {
                    let block = grid.get([x, y, z]);
                    used.insert(block);
                    blocks.push(block);
                }
            }
            answer["origin"] = json!([x0, y1 - 1, z]);
            answer["width"] = w.into();
            answer["height"] = h.into();
            answer["blocks"] = json!(blocks);
        }
        other => return Err(format!("no preview view called {other} (try map or slice)")),
    }
    let mut colors = Map::new();
    let mut names = Map::new();
    for id in used.into_iter().filter(|id| *id != 0) {
        if let Some(material) = world.palette.get(id) {
            colors.insert(id.to_string(), hex(material.color).into());
        }
        let name = registry
            .get(id)
            .map(|def| def.name.clone())
            .or_else(|| world.palette.get(id).map(|m| m.name.clone()));
        if let Some(name) = name {
            names.insert(id.to_string(), name.into());
        }
    }
    answer["colors"] = Value::Object(colors);
    answer["names"] = Value::Object(names);
    Ok(answer)
}
