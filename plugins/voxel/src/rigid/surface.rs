//! Batch a moving grid by the same surface keys as terrain, across section borders.
use super::{Point, compound};
use crate::{Grid, Surface, World, grid, light, mesher, registry, smooth, water};
use blockloom_plugin_api::mesh::{
    ColliderKind, MAX_MATERIAL_GROUPS, MAX_TEXTURE_LAYERS, MAX_VERTICES, MaterialGroup, MeshBlend,
    MeshBody, MeshData, MeshMember, MeshSubmission,
};
use blockloom_plugin_sdk::{Error, Value, json};
use std::collections::BTreeMap;

type Key = (Option<grid::Block>, Option<String>);

fn append(target: &mut mesher::Group, mut source: mesher::Group) {
    let offset = (target.positions.len() / 3) as u32;
    target
        .indices
        .extend(source.indices.into_iter().map(|i| i + offset));
    target.positions.append(&mut source.positions);
    target.colors.append(&mut source.colors);
    target.normals.append(&mut source.normals);
    target.uvs.append(&mut source.uvs);
    target.layers.append(&mut source.layers);
}

#[derive(Default)]
pub(crate) struct SurfaceMesh {
    pub geometry: mesher::Group,
    pub materials: Vec<MaterialGroup>,
    textures: Vec<String>,
}

pub(crate) fn surface(world: &World, grid: &Grid, pivot: Point) -> Result<SurfaceMesh, Error> {
    let mut batches: BTreeMap<Key, mesher::Group> = BTreeMap::new();
    let rules = light::LightRules::new(&world.registry, &world.palette);
    let levels = water::Levels::new(&world.registry);
    let family = world.registry.families();
    let looks = world.registry.looks_at(world.seed);
    let textures = (world.settings.texture_arrays && world.surface == Surface::Cubes)
        .then(|| world.registry.texture_layers())
        .filter(|t| !t.is_empty() && t.len() <= MAX_TEXTURE_LAYERS);
    let shading = mesher::Shading {
        rules: Some(&rules),
        family: Some(&family),
        array: textures.as_deref(),
        looks: (!looks.is_empty()).then_some(&looks),
        water: (!levels.is_empty()).then_some(&levels),
        ..Default::default()
    };
    let mut vertices = 0;
    for section in grid.section_addresses() {
        let base = section.map(|n| n * grid::SECTION);
        let local = match world.surface {
            Surface::Cubes => mesher::mesh_region_with(
                grid,
                &world.palette,
                Some(&world.registry),
                shading,
                base,
                [grid::SECTION; 3],
                world.voxel,
            ),
            Surface::Smooth => smooth::mesh_chunk(grid, &world.palette, section, world.voxel)
                .into_iter()
                .map(|(glow, group)| ((glow, None), group))
                .collect(),
        };
        for (key, mut group) in local {
            if group.indices.is_empty() {
                continue;
            }
            vertices += group.positions.len() / 3;
            if vertices > MAX_VERTICES
                || (batches.len() == MAX_MATERIAL_GROUPS && !batches.contains_key(&key))
            {
                return Err(Error::new(
                    "Moving mesh is too complex: split the structure or use fewer materials",
                ));
            }
            for p in group.positions.as_chunks_mut::<3>().0 {
                for a in 0..3 {
                    p[a] = p[a] + base[a] as f32 * world.voxel - pivot[a];
                }
            }
            match batches.entry(key) {
                std::collections::btree_map::Entry::Vacant(v) => {
                    v.insert(group);
                }
                std::collections::btree_map::Entry::Occupied(mut v) => append(v.get_mut(), group),
            }
        }
    }
    let has_uvs = batches.values().any(|group| !group.uvs.is_empty());
    let has_layers = batches.values().any(|group| !group.layers.is_empty());
    let mut output = SurfaceMesh::default();
    if has_layers {
        output.textures = textures.unwrap_or_default();
    }
    for ((key, texture), mut group) in batches {
        let array = texture.as_deref() == Some(mesher::ARRAY);
        let emission = key
            .and_then(|m| world.palette.get(m))
            .filter(|m| m.emission > 0.)
            .map(|m| m.color.map(|c| c * m.emission));
        let blend = match group.layer {
            registry::Layer::Opaque => MeshBlend::Opaque,
            registry::Layer::Cutout => MeshBlend::Cutout,
            registry::Layer::Translucent => MeshBlend::Translucent,
        };
        let count = group.positions.len() / 3;
        output.materials.push(MaterialGroup {
            vertices: count as u32,
            indices: group.indices.len() as u32,
            texture: group.texture.take().filter(|_| !array),
            tile_texture: group.tile_texture && !array,
            emission,
            blend,
            array,
        });
        // All attributes use the same index space, including the untextured faces.
        if has_layers && !array {
            group.layers.resize(count, 0);
        }
        if has_uvs && group.uvs.is_empty() {
            group.uvs.resize(count * 2, 0.);
        }
        if output.geometry.positions.is_empty() {
            output.geometry = group;
        } else {
            append(&mut output.geometry, group);
        }
    }
    Ok(output)
}

pub(crate) fn effect(
    world: &World,
    grid: &Grid,
    name: String,
    origin: Point,
    member: MeshMember,
    body: MeshBody,
    collider_kind: ColliderKind,
) -> Result<Value, Error> {
    let pivot = member.grid_origin.map(|v| -v);
    let pieces = if collider_kind == ColliderKind::Compound {
        compound(grid, world.voxel, pivot)?
    } else {
        Default::default()
    };
    let SurfaceMesh {
        geometry,
        mut materials,
        textures,
    } = surface(world, grid, pivot)?;
    let single = if materials.len() == 1 {
        materials.pop().unwrap()
    } else {
        Default::default()
    };
    let lighting = if textures.is_empty() {
        0
    } else {
        world.settings.lighting_texels
    };
    let mesh = MeshSubmission {
        data: MeshData {
            name,
            origin,
            positions: geometry.positions,
            normals: geometry.normals,
            colors: geometry.colors,
            indices: geometry.indices,
            uvs: geometry.uvs,
            layers: geometry.layers,
            texture_layers: textures,
            texture: single.texture,
            emission: single.emission,
            blend: single.blend,
            roughness: 0.9,
            transition_ms: 0,
            collider: true,
            collider_kind,
            collider_boxes: pieces.boxes,
            member: Some(member),
            body: Some(body),
            cull_cell: None,
            gpu: None,
        },
        collider_hulls: pieces.hulls,
        tile_texture: single.tile_texture,
        lighting_texels: lighting,
        material_groups: materials,
    };
    mesh.check().map_err(Error::new)?;
    let mut value = crate::terrain_effect(&mesh.data, mesh.tile_texture);
    if !mesh.collider_hulls.is_empty() {
        value["collider_hulls"] = json!(mesh.collider_hulls);
    }
    if !mesh.material_groups.is_empty() {
        value["material_groups"] = json!(mesh.material_groups);
    }
    if mesh.lighting_texels != 0 {
        value["lighting_texels"] = json!(mesh.lighting_texels);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Settings, assembly};

    fn deck(array: bool) -> MeshSubmission {
        let mut w = World::new(&Settings {
            size: [64., 8., 8.],
            preset: "empty".into(), lighting: false, ticks: false, texture_arrays: array, lighting_texels: 16,
            blocks: vec![
                r##"{"name":"lamp","id":30,"emission":6,"color":"#ffd069","embed":{"into":["*"]}}"##.into(),
                r##"{"name":"water","id":20,"layer":"translucent","fluid":{"rate":4},"color":"#457be7"}"##.into(),
                r#"{"name":"board","id":8,"textures":{"all":"board.png"}}"#.into(),
            ],
            ..Default::default()
        }).unwrap();
        w.generate("empty", 0).unwrap();
        for x in 0..34 {
            w.grid.set([x, 0, 0], 8);
        }
        for x in [31, 32] {
            let at = [x, 1, 0];
            let answer = w.transact(
                "edit_batch",
                json!({"ops":[
                    {"op":"place","cell":at,"material":"stone"},
                    {"op":"chip","cell":at,"region":[[1,2,1],[7,8,7]]},
                    {"op":"embed","cell":at,"region":[[3,2,3],[5,8,5]],"material":"lamp"},
                    {"op":"pour","cell":at,"sub":[1,2,1],"material":"water","amount":96}
                ]}),
                |_| None,
            );
            assert_eq!(answer["status"], "accepted", "{answer}");
        }
        let lifted = assembly::assemble(
            &mut w,
            [0; 3],
            [33, 1, 0],
            "deck",
            assembly::Authority::Kinematic,
        )
        .unwrap();
        let effect = lifted["effects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == "assembly/1")
            .unwrap();
        let mesh: MeshSubmission = serde_json::from_value(effect.clone()).unwrap();
        mesh.check().unwrap();
        let (_, _, _, _, members, _) = crate::decode_checkpoint(&w, w.checkpoint()).unwrap();
        let restored: MeshSubmission =
            serde_json::from_value(members[&1].mesh(&w).unwrap()).unwrap();
        assert_eq!(mesh, restored);
        mesh
    }

    #[test]
    fn repeated_cube_and_atlas_overlay_can_use_the_same_image() {
        let mut w = World::new(&Settings {
            size: [2.; 3],
            preset: "empty".into(),
            texture_arrays: false,
            blocks: vec![
                r#"{"name":"frame","id":9,"textures":{"all":"frame.png"},"model":{"kind":"mesh","positions":[0,0,0, 1,0,0, 0,1,0],"uvs":[0,0, 1,0, 0,1]}}"#.into(),
            ],
            ..Default::default()
        }).unwrap();
        w.generate("empty", 0).unwrap();
        w.grid.set([0; 3], 9);
        let result = assembly::assemble(
            &mut w,
            [0; 3],
            [0; 3],
            "frame",
            assembly::Authority::Kinematic,
        )
        .unwrap();
        let mesh: MeshSubmission = serde_json::from_value(
            result["effects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["name"] == "assembly/1")
                .unwrap()
                .clone(),
        )
        .unwrap();
        mesh.check().unwrap();
        assert_eq!(mesh.material_groups.len(), 2);
        for group in &mesh.material_groups {
            assert_eq!(group.texture.as_deref(), Some("frame.png"));
            assert_eq!(group.tile_texture, group.vertices == 24);
        }
        assert_eq!(mesh.collider_kind, ColliderKind::Compound);
        assert_eq!(mesh.collider_boxes.len(), 1);
    }

    #[test]
    fn deck_batches_two_sections_and_keeps_glow_off_the_boards() {
        let plain = deck(false);
        let arrayed = deck(true);
        assert_eq!(plain.positions, arrayed.positions);
        assert_eq!(plain.uvs, arrayed.uvs);
        assert_eq!(plain.indices, arrayed.indices);
        assert_eq!(plain.collider_boxes, arrayed.collider_boxes);
        for (mesh, array) in [(&plain, false), (&arrayed, true)] {
            assert_eq!(mesh.material_groups.len(), 4, "{:?}", mesh.material_groups);
            assert!(mesh.emission.is_none());
            assert_eq!(mesh.lighting_texels, if array { 16 } else { 0 });
            let mut at = 0;
            let mut seen = [0; 3];
            let offset = mesh.member.as_ref().unwrap().grid_origin;
            for g in &mesh.material_groups {
                let end = at + g.vertices as usize;
                let points = &mesh.positions.as_chunks::<3>().0[at..end];
                if let Some(glow) = g.emission {
                    assert_eq!(glow[0], 6.);
                    assert_eq!(g.blend, MeshBlend::Opaque);
                    assert!(
                        points
                            .iter()
                            .all(|p| (0.375..=0.625).contains(&(p[2] - offset[2])))
                    );
                    assert!(points.iter().any(|p| p[0] - offset[0] < 32.));
                    assert!(points.iter().any(|p| p[0] - offset[0] > 32.));
                    seen[0] += 1;
                } else if g.blend == MeshBlend::Translucent {
                    assert!(
                        mesh.colors.as_chunks::<4>().0[at..end]
                            .iter()
                            .all(|c| c[3] < 1.)
                    );
                    seen[1] += 1;
                } else if g.array || g.texture.is_some() {
                    assert_eq!(g.array, array);
                    assert_eq!(g.tile_texture, !array);
                    assert_eq!(g.texture.as_deref(), (!array).then_some("board.png"));
                    assert!(points.iter().all(|p| p[1] - offset[1] <= 1.));
                    assert!(mesh.uvs[at * 2..end * 2].iter().any(|&v| v >= 31.));
                    seen[2] += 1;
                }
                at = end;
            }
            assert_eq!(seen, [1, 1, 1]);
        }
    }
}
