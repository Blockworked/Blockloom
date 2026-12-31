//! One body has one collision mesh and one or more visual surfaces.

use super::{alpha_mode, raster_mesh};
use crate::plugin_arrays::{ArrayMaterial, ArraySurface, TextureArrays};
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use blockloom_plugin_api::mesh::{MeshBlend, MeshSubmission};
use std::{collections::HashMap, ops::Range, path::Path};

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Textures<'w> {
    server: Option<Res<'w, AssetServer>>,
    arrays: Option<ResMut<'w, TextureArrays>>,
    materials: Option<ResMut<'w, Assets<ArrayMaterial>>>,
    images: Option<ResMut<'w, Assets<Image>>>,
}

impl Textures<'_> {
    pub(super) fn image(
        &mut self,
        dir: Option<&Path>,
        cache: &mut Materials,
        path: &str,
        tile: bool,
    ) -> Option<Handle<Image>> {
        let server = self.server.as_deref()?;
        let source = cache
            .textures
            .entry(path.to_owned())
            .or_insert_with(|| server.load(crate::world::asset_path(dir, path)))
            .clone();
        if tile && let (Some(arrays), Some(pool)) = (self.arrays.as_mut(), self.images.as_ref()) {
            Some(arrays.tile(source, pool))
        } else {
            Some(source)
        }
    }

    pub(super) fn clear(&mut self, preview: bool) {
        let Some(arrays) = self.arrays.as_mut() else {
            return;
        };
        if preview && let Some(pool) = self.images.as_deref() {
            arrays.restart_preview(pool);
        } else {
            arrays.clear();
        }
    }
}

#[derive(Default)]
pub(crate) struct Materials {
    standard: HashMap<([u32; 4], Option<AssetId<Image>>, MeshBlend), Handle<StandardMaterial>>,
    textures: HashMap<String, Handle<Image>>,
    arrays: HashMap<([u32; 4], Vec<String>, MeshBlend), Handle<ArrayMaterial>>,
}

pub(crate) enum Material {
    Standard(Handle<StandardMaterial>),
    Guide(Handle<StandardMaterial>),
    Array(Handle<ArrayMaterial>),
}

pub(crate) struct Surface {
    pub mesh: Handle<Mesh>,
    pub material: Material,
}

impl Surface {
    pub fn insert(&self, entity: &mut EntityCommands) {
        entity.insert(Mesh3d(self.mesh.clone()));
        match &self.material {
            Material::Standard(handle) => {
                entity.insert(MeshMaterial3d(handle.clone()));
            }
            Material::Guide(handle) => {
                entity.insert((MeshMaterial3d(handle.clone()), bevy::light::NotShadowCaster));
            }
            Material::Array(handle) => {
                entity.insert(MeshMaterial3d(handle.clone()));
            }
        }
    }

    pub fn attach(&self, commands: &mut Commands, parent: Entity) -> Entity {
        let mut entity =
            commands.spawn((ChildOf(parent), Transform::IDENTITY, Visibility::Inherited));
        self.insert(&mut entity);
        entity.id()
    }
}

pub(super) struct Published {
    pub main: Surface,
    pub parts: Vec<(Entity, Surface)>,
    pub fixed: Option<([f32; 3], usize)>,
}

pub(crate) struct Draw<'a> {
    data: &'a MeshSubmission,
    vertices: Range<usize>,
    indices: &'a [u32],
    emission: [f32; 3],
    texture: Option<&'a str>,
    array: bool,
    tile: bool,
    blend: MeshBlend,
}

/// The plugin host has already checked the ranges and every index.
pub(crate) fn draws(data: &MeshSubmission) -> impl Iterator<Item = Draw<'_>> {
    let mut first = 0;
    let mut offset = 0;
    (0..data.material_groups.len().max(1)).map(move |i| {
        if let Some(group) = data.material_groups.get(i) {
            let vertices = first..first + group.vertices as usize;
            let indices = offset..offset + group.indices as usize;
            first = vertices.end;
            offset = indices.end;
            Draw {
                data,
                vertices,
                indices: &data.indices[indices],
                emission: group.emission.unwrap_or_default(),
                texture: group.texture.as_deref(),
                array: group.array,
                tile: group.tile_texture,
                blend: group.blend,
            }
        } else {
            Draw {
                data,
                vertices: 0..data.vertex_count(),
                indices: &data.indices,
                emission: data.emission.unwrap_or_default(),
                texture: data.texture.as_deref(),
                array: !data.texture_layers.is_empty(),
                tile: data.tile_texture,
                blend: data.blend,
            }
        }
    })
}

/// Whether the mesh had as many texture coordinates to replace.
pub(crate) fn set_uvs(
    meshes: &mut Assets<Mesh>,
    id: AssetId<Mesh>,
    change: &blockloom_plugin_api::mesh::MeshUvs,
) -> bool {
    let uvs = change.uvs.as_chunks::<2>().0;
    let fits = meshes
        .get(id)
        .and_then(|mesh| mesh.attribute(Mesh::ATTRIBUTE_UV_0))
        .is_some_and(|old| old.len() == uvs.len());
    if fits && let Some(mut mesh) = meshes.get_mut(id) {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.to_vec());
    }
    fits
}

impl Draw<'_> {
    pub fn geometry(&self) -> Mesh {
        let data = self.data;
        if let Some(gpu) = &data.gpu
            && gpu.quads.is_none()
        {
            return raster_mesh(data, gpu.vertices as usize);
        }
        let r = self.vertices.clone();
        let indices = if r.start == 0 {
            self.indices.to_vec()
        } else {
            self.indices.iter().map(|&n| n - r.start as u32).collect()
        };
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            data.positions.as_chunks::<3>().0[r.clone()].to_vec(),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_NORMAL,
            data.normals.as_chunks::<3>().0[r.clone()].to_vec(),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_COLOR,
            data.colors.as_chunks::<4>().0[r.clone()].to_vec(),
        )
        .with_inserted_indices(Indices::U32(indices));
        if !data.uvs.is_empty() {
            mesh = mesh.with_inserted_attribute(
                Mesh::ATTRIBUTE_UV_0,
                data.uvs.as_chunks::<2>().0[r.clone()].to_vec(),
            );
        }
        if self.array {
            let texels = f32::from(data.lighting_texels);
            let layers: Vec<[f32; 2]> =
                data.layers[r].iter().map(|&l| [l as f32, texels]).collect();
            mesh = mesh.with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, layers);
        }
        mesh
    }

    pub fn material(
        &self,
        dir: Option<&Path>,
        cache: &mut Materials,
        materials: &mut Assets<StandardMaterial>,
        textures: &mut Textures,
    ) -> Material {
        let [r, g, b] = self.emission;
        let bits = [self.data.roughness, r, g, b].map(f32::to_bits);
        let base = || StandardMaterial {
            base_color: Color::WHITE,
            perceptual_roughness: self.data.roughness.clamp(0.05, 1.0),
            emissive: LinearRgba::rgb(r, g, b),
            alpha_mode: alpha_mode(self.blend),
            unlit: self.blend == MeshBlend::Guide,
            ..default()
        };
        if self.array
            && let (Some(arrays), Some(pool), Some(stacks)) = (
                textures.arrays.as_mut(),
                textures.images.as_mut(),
                textures.materials.as_mut(),
            )
        {
            let key = (bits, self.data.texture_layers.clone(), self.blend);
            return Material::Array(
                cache
                    .arrays
                    .entry(key)
                    .or_insert_with(|| {
                        let array = arrays.array(
                            &self.data.texture_layers,
                            dir,
                            textures.server.as_deref(),
                            pool,
                        );
                        stacks.add(ArrayMaterial {
                            base: base(),
                            extension: ArraySurface { array },
                        })
                    })
                    .clone(),
            );
        }
        let texture = self
            .texture
            .and_then(|path| textures.image(dir, cache, path, self.tile));
        let key = (bits, texture.as_ref().map(Handle::id), self.blend);
        let handle = cache
            .standard
            .entry(key)
            .or_insert_with(|| {
                materials.add(StandardMaterial {
                    base_color_texture: texture,
                    ..base()
                })
            })
            .clone();
        if self.blend == MeshBlend::Guide {
            Material::Guide(handle)
        } else {
            Material::Standard(handle)
        }
    }
}
