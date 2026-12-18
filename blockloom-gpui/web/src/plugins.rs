//! Only linked, trusted plugin operations are exposed. The project contains data.
use blockloom_voxel::embedded::Recipe;
use serde_json::json;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub fn bake_voxel(recipe: &str) -> Result<String, JsValue> {
    if recipe.len() > 16_384 {
        return Err("Voxel edits are too large: reset the world".into());
    }
    let recipe: Recipe =
        serde_json::from_str(recipe).map_err(|_| "Invalid voxel settings: reset the world")?;
    let groups = recipe.bake()?;
    let vertices: usize = groups.iter().map(|g| g.positions.len() / 3).sum();
    if !(3..=16_000).contains(&vertices) {
        return Err("Voxel mesh is empty or too dense: use fewer blocks or another seed".into());
    }
    let mut positions = Vec::with_capacity(3 * vertices);
    let mut normals = Vec::with_capacity(3 * vertices);
    let mut colors = Vec::with_capacity(3 * vertices);
    let mut indices = vec![];
    for group in groups {
        let base = (positions.len() / 3) as u32;
        indices.extend(group.indices.into_iter().map(|v| base + v));
        positions.extend(group.positions.into_iter().map(|v| v as i32));
        normals.extend(group.normals.into_iter().map(|v| (v * 127.) as i8));
        for rgba in group.colors.chunks_exact(4) {
            colors.extend(rgba[..3].iter().map(|v| (v * 255.).round() as u8));
        }
    }
    Ok(
        json!({"positions":positions,"normals":normals,"colors":colors,"indices":indices})
            .to_string(),
    )
}

#[wasm_bindgen]
pub fn import_palette(text: &str) -> Result<String, JsValue> {
    if text.len() > 128 * 1024 {
        return Err("Palette too large: choose a .gpl file under 128 KiB".into());
    }
    let listing = blockloom_example_palette::swatches(text)
        .map_err(|why| format!("Invalid palette: {why}"))?;
    Ok(listing.to_string())
}

// Shapes in the scene use actor-centred coordinates. Rapier cells start at
// their lower corner, so a mirrored cell's coordinate is -index - 1.
pub(crate) fn voxel_collider(
    actor: &blockloom_core::project::Actor,
    scale: [f32; 3],
    meshes: &serde_json::Value,
) -> Option<rapier3d::prelude::ColliderBuilder> {
    use blockloom_core::scene::Visual;
    use rapier3d::prelude::{ColliderBuilder, IVector, Vector};
    let Visual::Model {
        path, scale: size, ..
    } = actor.visual()?
    else {
        return None;
    };
    let recipe: Recipe = serde_json::from_value(meshes.get(path)?.get("voxel")?.clone()).ok()?;
    let cells = recipe.occupied().ok()?;
    if cells.is_empty() {
        return None;
    }
    let n = recipe.side;
    let cell: [f32; 3] =
        std::array::from_fn(|i| ((scale[i] * size[i]).abs() / n as f32).clamp(0.0001, 1e4));
    let voxels: Vec<_> = cells
        .into_iter()
        .map(|p| {
            IVector::from_array(std::array::from_fn(|i| {
                let index = p[i] - n / 2;
                if scale[i] < 0. { -index - 1 } else { index }
            }))
        })
        .collect();
    Some(ColliderBuilder::voxels(Vector::from_array(cell), &voxels))
}
