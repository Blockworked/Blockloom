//! Texture arrays for plugin meshes: one image per stack of `texture_layers`,
//! drawn by a standard material whose base color reads the vertex's layer.
use bevy::asset::{LoadState, RenderAssetUsages};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor,
    TextureViewDimension,
};
use bevy::shader::ShaderRef;
use std::collections::HashMap;
mod mips;

pub type ArrayMaterial = ExtendedMaterial<StandardMaterial, ArraySurface>;

pub fn register(app: &mut App) {
    bevy::asset::embedded_asset!(app, "shaders/plugin_arrays.wesl");
    app.add_plugins(MaterialPlugin::<ArrayMaterial>::default())
        .init_resource::<TextureArrays>()
        .add_systems(Update, (fill_arrays, fill_tiles));
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct ArraySurface {
    #[texture(100, dimension = "2d_array")]
    #[sampler(101)]
    pub array: Handle<Image>,
}

impl MaterialExtension for ArraySurface {
    fn fragment_shader() -> ShaderRef {
        shader()
    }
    fn prepass_fragment_shader() -> ShaderRef {
        shader()
    }
    fn deferred_fragment_shader() -> ShaderRef {
        shader()
    }
}

fn shader() -> ShaderRef {
    ShaderRef::Path(
        bevy::asset::AssetPath::from_path_buf(bevy::asset::embedded_path!(
            "shaders/plugin_arrays.wesl"
        ))
        .with_source("embedded"),
    )
}

/// The arrays made so far, one per distinct list of layer paths.
#[derive(Resource, Default)]
pub struct TextureArrays {
    stacks: HashMap<Vec<String>, Stack>,
    tiles: HashMap<AssetId<Image>, Tile>,
}

struct Tile {
    source: Handle<Image>,
    copy: Handle<Image>,
    requested: bool,
}

struct Stack {
    sources: Vec<Handle<Image>>,
    array: Handle<Image>,
    filled: bool,
}

impl TextureArrays {
    pub(crate) fn ready(&self, handle: &Handle<Image>) -> bool {
        self.stacks
            .values()
            .all(|stack| stack.array != *handle || stack.filled)
    }

    pub fn clear(&mut self) {
        self.stacks.clear();
        self.tiles.clear();
    }

    // Replacing a preview shouldn't drop a ready GPU image for a frame.
    // Keep a bounded reserve for surfaces that went out of view during an edit.
    pub(crate) fn restart_preview(&mut self, images: &Assets<Image>) {
        self.stacks.clear();
        let mut bytes = 32 * 1024 * 1024_usize;
        let mut slots = 128;
        self.tiles.retain(|_, tile| {
            if std::mem::take(&mut tile.requested) {
                return true;
            }
            let size = |h: &Handle<Image>| images.get(h)?.data.as_ref().map(Vec::len);
            let (Some(a), Some(b)) = (size(&tile.source), size(&tile.copy)) else {
                return false;
            };
            if slots == 0 || a.saturating_add(b) > bytes {
                return false;
            }
            bytes -= a + b;
            slots -= 1;
            true
        });
    }

    /// An image can also be used by a smooth material or atlas in this world.
    pub fn tile(&mut self, source: Handle<Image>, images: &Assets<Image>) -> Handle<Image> {
        let tile = self.tiles.entry(source.id()).or_insert_with(|| Tile {
            source,
            copy: images.reserve_handle(),
            requested: true,
        });
        tile.requested = true;
        tile.copy.clone()
    }

    /// The array for these layers, project paths read from `dir`: white
    /// until every source has loaded (or failed, which leaves that layer
    /// white).
    pub fn array(
        &mut self,
        layers: &[String],
        dir: Option<&std::path::Path>,
        server: Option<&AssetServer>,
        images: &mut Assets<Image>,
    ) -> Handle<Image> {
        if let Some(stack) = self.stacks.get(layers) {
            return stack.array.clone();
        }
        let sources = server.map_or_else(Vec::new, |server| {
            layers
                .iter()
                .map(|path| server.load(crate::world::asset_path(dir, path)))
                .collect()
        });
        let array = images.add(stacked(1, 1, vec![[255; 4]; layers.len()]));
        self.stacks.insert(
            layers.to_vec(),
            Stack {
                sources,
                array: array.clone(),
                filled: false,
            },
        );
        array
    }
}

fn tile_sampler() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Nearest,
        ..ImageSamplerDescriptor::linear()
    })
}

fn fill_tiles(
    arrays: Res<TextureArrays>,
    mut images: ResMut<Assets<Image>>,
    mut events: MessageReader<AssetEvent<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let changed: std::collections::HashSet<_> = events
        .read()
        .filter_map(|event| match event {
            AssetEvent::Modified { id } | AssetEvent::Added { id }
                if arrays.tiles.contains_key(id) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .collect();
    let mut replaced = Vec::new();
    for Tile {
        source, copy: tile, ..
    } in arrays.tiles.values()
    {
        let ready = images.contains(tile.id());
        if ready && !changed.contains(&source.id()) {
            continue;
        }
        if let Some(mut image) = images.get(source).cloned() {
            image.sampler = tile_sampler();
            mips::generate(&mut image);
            images.insert(tile.id(), image).unwrap();
            if ready {
                replaced.push(tile.id());
            }
        }
    }
    if !replaced.is_empty() {
        let stale: Vec<_> = materials
            .iter()
            .filter_map(|(id, m)| {
                m.base_color_texture
                    .as_ref()
                    .filter(|h| replaced.contains(&h.id()))
                    .map(|_| id)
            })
            .collect();
        for id in stale {
            if let Some(mut material) = materials.get_mut(id) {
                let _: &mut StandardMaterial = &mut material;
            }
        }
    }
}

/// Stack one image per layer, each `w` by `h` RGBA texels (or a single
/// color per layer when `w` and `h` are 1).
fn stacked(w: u32, h: u32, layers: Vec<[u8; 4]>) -> Image {
    let bytes = layers
        .iter()
        .flat_map(|c| std::iter::repeat_n(*c, (w * h) as usize).flatten())
        .collect();
    from_bytes(w, h, layers.len() as u32, bytes)
}

fn from_bytes(w: u32, h: u32, count: u32, bytes: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: count.max(1),
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::D2Array),
        ..default()
    });
    image.sampler = tile_sampler();
    mips::generate(&mut image);
    image
}

/// One layer's RGBA texels at `w` by `h`, scaled nearest from the source.
fn layer_texels(source: Option<&Image>, w: u32, h: u32) -> Vec<u8> {
    let rgba = source.and_then(|image| {
        let size = image.size();
        let rgba = image.clone().try_into_dynamic().ok()?.to_rgba8().into_raw();
        Some((size.x, size.y, rgba))
    });
    let Some((sw, sh, rgba)) = rgba.filter(|(sw, sh, _)| *sw > 0 && *sh > 0) else {
        return vec![255; (w * h * 4) as usize];
    };
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let i = (((y * sh / h) * sw + x * sw / w) * 4) as usize;
            out.extend_from_slice(&rgba[i..i + 4]);
        }
    }
    out
}

// Bound cross-axis expansion when a wide layer meets a tall one.
fn stack_size(sizes: impl Iterator<Item = (u32, u32)>, count: usize) -> (u32, u32) {
    let (mut w, mut h) = sizes.fold((1u32, 1u32), |(w, h), (x, y)| (w.max(x), h.max(y)));
    let pixels = (mips::BYTE_LIMIT / 4 / count.max(1)).max(1) as u64;
    if u64::from(w) * u64::from(h) > pixels {
        warn!(
            "Plugin texture array exceeds 256 MiB: reduce tile dimensions or disable texture arrays to keep full resolution"
        );
        // Keep the shorter axis intact where possible, and still draw every layer.
        let side = pixels.isqrt() as u32;
        if w.min(h) > side {
            return (side, side);
        }
        if w > h {
            w = (pixels / u64::from(h)) as u32;
        } else {
            h = (pixels / u64::from(w)) as u32;
        }
    }
    (w, h)
}

/// Fill each array once its sources have all settled.
fn fill_arrays(
    mut arrays: ResMut<TextureArrays>,
    server: Option<Res<AssetServer>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: Option<ResMut<Assets<ArrayMaterial>>>,
    mut events: MessageReader<AssetEvent<Image>>,
) {
    let Some(server) = server else {
        return;
    };
    for event in events.read() {
        if let AssetEvent::Modified { id } | AssetEvent::Added { id } = event {
            for stack in arrays.stacks.values_mut() {
                if stack.filled && stack.sources.iter().any(|s| s.id() == *id) {
                    stack.filled = false;
                }
            }
        }
    }
    for stack in arrays.stacks.values_mut().filter(|s| !s.filled) {
        let settled = stack.sources.iter().all(|h| {
            matches!(
                server.load_state(h.id()),
                LoadState::Loaded | LoadState::Failed(_)
            )
        });
        if !settled {
            continue;
        }
        let sizes = stack
            .sources
            .iter()
            .filter_map(|s| images.get(s.id()))
            .map(|i| (i.width(), i.height()));
        let (w, h) = stack_size(sizes, stack.sources.len());
        let bytes = stack
            .sources
            .iter()
            .flat_map(|s| layer_texels(images.get(s.id()), w, h))
            .collect();
        let image = from_bytes(w, h, stack.sources.len() as u32, bytes);
        if let Some(mut target) = images.get_mut(stack.array.id()) {
            *target = image;
        }
        stack.filled = true;
        if let Some(materials) = materials.as_mut() {
            prepare_again(materials, stack.array.id());
        }
    }
}

/// A material keeps the bind group it was prepared with, so the ones made
/// while an array was still white would go on drawing white (flat vertex
/// colors) once it fills. Touching them prepares them again.
fn prepare_again(materials: &mut Assets<ArrayMaterial>, array: AssetId<Image>) {
    let stale: Vec<_> = materials
        .iter()
        .filter(|(_, m)| m.extension.array.id() == array)
        .map(|(id, _)| id)
        .collect();
    for id in stale {
        // Only a mutable borrow marks the asset changed.
        if let Some(mut material) = materials.get_mut(id) {
            let _: &mut ArrayMaterial = &mut material;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn layers_scale_to_the_stack_and_missing_ones_are_white() {
        let mut small = Image::new(
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![10, 20, 30, 255],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        small.sampler = ImageSampler::Default;
        assert_eq!(
            layer_texels(Some(&small), 2, 2),
            [10, 20, 30, 255].repeat(4)
        );
        assert_eq!(layer_texels(None, 1, 2), vec![255; 8]);
        let image = stacked(1, 1, vec![[255; 4]; 3]);
        assert_eq!(image.texture_descriptor.size.depth_or_array_layers, 3);
        assert_eq!(
            image.texture_view_descriptor.unwrap().dimension,
            Some(TextureViewDimension::D2Array)
        );
    }

    #[test]
    fn mixed_aspects_keep_every_row_and_column_with_bounded_expansion() {
        let sizes = [(64, 16), (16, 64)];
        assert_eq!(stack_size(sizes.into_iter(), 2), (64, 64));
        assert_eq!(
            stack_size([(8192, 1), (1, 8192)].into_iter(), 2),
            (5792, 5792)
        );
        assert_eq!(
            stack_size([(u32::MAX, u32::MAX)].into_iter(), 256),
            (512, 512)
        );
        assert_eq!(stack_size([(2048, 256)].into_iter(), 256), (1024, 256));
        assert_eq!(stack_size([(256, 2048)].into_iter(), 256), (256, 1024));
        for (w, h) in sizes {
            let pixels = (0..h)
                .flat_map(|y| (0..w).flat_map(move |x| [x as u8, y as u8, 0, 255]))
                .collect();
            let mut image = from_bytes(w, h, 1, pixels);
            image.texture_view_descriptor = None;
            let bytes = layer_texels(Some(&image), 64, 64);
            for (i, pixel) in bytes.chunks_exact(4).enumerate() {
                assert_eq!(
                    pixel,
                    &[
                        (i % 64 * w as usize / 64) as u8,
                        (i / 64 * h as usize / 64) as u8,
                        0,
                        255
                    ]
                );
            }
        }
    }

    #[test]
    fn tile_handles_follow_the_source_without_changing_the_original() {
        let mut app = App::new();
        app.init_resource::<TextureArrays>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>()
            .add_message::<AssetEvent<Image>>()
            .add_systems(Update, fill_tiles);
        let source = app.world().resource::<Assets<Image>>().reserve_handle();
        let request = |app: &mut App| {
            app.world_mut()
                .resource_scope(|world, mut arrays: Mut<TextureArrays>| {
                    arrays.tile(source.clone(), world.resource::<Assets<Image>>())
                })
        };
        let tile = request(&mut app);
        assert_ne!(source, tile);
        assert_eq!(tile, request(&mut app));
        app.update();
        for value in [40, 90] {
            let mut image = Image::default();
            image.data = Some(vec![value; 4]);
            image.sampler = ImageSampler::linear();
            app.world_mut()
                .resource_mut::<Assets<Image>>()
                .insert(source.id(), image)
                .unwrap();
            app.world_mut()
                .write_message(AssetEvent::<Image>::Modified { id: source.id() });
            app.update();
            let images = app.world().resource::<Assets<Image>>();
            assert_eq!(images.get(&tile).unwrap().data, Some(vec![value; 4]));
            assert_eq!(images.get(&source).unwrap().sampler, ImageSampler::linear());
            assert_eq!(images.get(&tile).unwrap().sampler, tile_sampler());
            // A preview rebuild, two hidden cuts and reappearance before the next update.
            app.world_mut()
                .resource_scope(|world, mut arrays: Mut<TextureArrays>| {
                    for _ in 0..3 {
                        arrays.restart_preview(world.resource::<Assets<Image>>());
                    }
                });
            assert_eq!(tile, request(&mut app));
            assert!(app.world().resource::<Assets<Image>>().contains(tile.id()));
        }
        app.world_mut().resource_mut::<TextureArrays>().clear();
        assert_ne!(tile, request(&mut app));
    }

    #[test]
    fn preview_reserve_limits_dormant_tiles_and_never_aliases_different_sources() {
        let mut images = Assets::<Image>::default();
        let mut arrays = TextureArrays::default();
        let mut sources = Vec::new();
        for _ in 0..130 {
            let source = images.add(Image::default());
            let tile = arrays.tile(source.clone(), &images);
            images.insert(tile.id(), Image::default()).unwrap();
            sources.push((source, tile));
        }
        arrays.restart_preview(&images);
        assert_eq!(arrays.tiles.len(), sources.len());
        let (used, expected) = &sources[0];
        for _ in 0..3 {
            assert_eq!(arrays.tile(used.clone(), &images), *expected);
            arrays.restart_preview(&images);
            assert_eq!(arrays.tiles.len(), 129);
        }
        let unseen = images.add(Image::default());
        let new = arrays.tile(unseen, &images);
        assert!(sources.iter().all(|(_, tile)| tile != &new));
        arrays.restart_preview(&images);
        arrays.restart_preview(&images);
        assert_eq!(arrays.tiles.len(), 128);
        assert!(arrays.tiles.values().all(|tile| tile.copy != new));
    }

    #[cfg(feature = "plugins")]
    fn voxel_and_smooth_copy(app: &mut App, path: &str, guard: &str) {
        use crate::engine::{Engine, InsertEngine};
        use crate::plugins::MeshOp;
        use blockloom_plugin_host::{native::NativeModule, services::HostServices, world::Effect};
        use serde_json::json;
        let id = "com.blockworked.voxel";
        let module = unsafe {
            NativeModule::from_entry(
                blockloom_voxel::blockloom_plugin_entry_v1,
                Default::default(),
                HostServices::new("0.0.1").for_plugin(id),
            )
        }
        .unwrap();
        let block = json!({"name":"tile","id":8,"color":"#ffffff","textures":{"all":path}});
        let part = json!({"name":"inset","id":9,"color":"#ffffff","textures":{"all":path},"embed":{"into":["*"]}});
        let guard = json!({"name":"guard","id":10,"color":"#ffffff","textures":{"all":guard}});
        let row = |array: bool, inset: bool| {
            let mut reply = module.call_json("world.start", &json!({"resources":[{"type_id":"world","payload":{
                "size":[4,4,4],"preset":"empty","solid":false,"lighting":false,"voxel_size":0.5,
                "texture_arrays":array,"blocks":[block.to_string(),part.to_string(),guard.to_string()],
                "edits":["fill 0 0 0 1 0 0 tile"]
            }}]})).unwrap();
            if inset {
                let mut cut = json!({"x":0,"y":0,"z":0,"x0":2,"y0":2,"z0":6,"x1":6,"y1":6,"z1":8});
                module.call_json("carve", &cut).unwrap();
                cut["material"] = json!("inset");
                reply = module.call_json("embed", &cut).unwrap();
            }
            let effect = reply["effects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|e| e["effect"] == "mesh")
                .unwrap_or_else(|| panic!("missing VOXEL surface: {reply}"));
            let Effect::Mesh(mesh) = serde_json::from_value(effect.clone()).unwrap() else {
                unreachable!()
            };
            assert_eq!(mesh.tile_texture, !array);
            assert_eq!(!mesh.texture_layers.is_empty(), array);
            if array {
                assert_eq!(mesh.texture_layers.len(), 2);
                assert!(mesh.layers.iter().all(|&layer| layer == 1));
            }
            mesh.check().unwrap();
            mesh
        };
        let (_, rx) = std::sync::mpsc::channel();
        let mut engine = Engine::new(rx, blockloom_core::scene::Mode::ThreeD);
        let full = row(false, false);
        let smooth = full.data.clone().into();
        for (name, x, y, mut mesh) in [
            ("tile", -1.0625, 0., full),
            ("smooth", 0.0625, 0., smooth),
            ("inset", -1.0625, -0.5, row(false, true)),
            ("array", 0.0625, -0.5, row(true, true)),
        ] {
            mesh.data.name = name.into();
            mesh.data.origin = [x, y, -0.5];
            engine.plugins.meshes.push(MeshOp::Put {
                plugin: id.into(),
                mesh,
            });
        }
        app.insert_engine(engine)
            .init_resource::<crate::plugin_meshes::PluginMeshes>()
            .add_systems(Update, crate::plugin_meshes::sync);
    }

    pub(crate) fn offscreen(setup: impl FnOnce(&mut App)) -> App {
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
                .set(crate::asset_plugin())
                .set(bevy::window::WindowPlugin {
                    primary_window: None,
                    ..default()
                })
                .set(bevy::render::RenderPlugin {
                    synchronous_pipeline_compilation: true,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
                .disable::<bevy::log::LogPlugin>()
                .disable::<bevy::audio::AudioPlugin>(),
        );
        register(&mut app);
        setup(&mut app);
        while app.plugins_state() == bevy::app::PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
        }
        app.finish();
        app.cleanup();
        app
    }

    /// Render the normal VOXEL path or two array materials bound before upload.
    fn render_filled_arrays(ordinary: bool, size: u32) -> Vec<u8> {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};
        use bevy::render::gpu_readback::{Readback, ReadbackComplete};
        use std::sync::{Arc, Mutex};
        let mut app = offscreen(|_| {});
        let array =
            app.world_mut()
                .resource_mut::<Assets<Image>>()
                .add(stacked(1, 1, vec![[255; 4]]));
        // A unit quad facing the camera; uvs repeat the 2x2 checker twice.
        let quad = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_POSITION,
            vec![
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4])
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0, 1.0, 1.0, 1.0]; 4])
        .with_inserted_attribute(
            Mesh::ATTRIBUTE_UV_0,
            vec![[0.0, 2.0], [2.0, 2.0], [2.0, 0.0], [0.0, 0.0]],
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0, 0.0]; 4])
        .with_inserted_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
        let quad = app.world_mut().resource_mut::<Assets<Mesh>>().add(quad);
        let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        let checker: Vec<u8> = (0..size)
            .flat_map(|y| (0..size).flat_map(move |x| if (x + y) % 2 == 0 { red } else { blue }))
            .collect();
        let path =
            std::env::temp_dir().join(format!("blockloom-voxel-{}-{size}.png", std::process::id()));
        let guard = path.with_extension("guard.png");
        if ordinary {
            #[cfg(feature = "plugins")]
            {
                let green = [0, 255, 0, 255].repeat((size * size) as usize);
                for file in [&path, &guard] {
                    image::save_buffer(file, &green, size, size, image::ColorType::Rgba8).unwrap();
                }
                voxel_and_smooth_copy(&mut app, path.to_str().unwrap(), guard.to_str().unwrap());
            }
        } else {
            for (x, alpha_mode) in [(-1.1, AlphaMode::Opaque), (0.1, AlphaMode::Mask(0.5))] {
                let material =
                    app.world_mut()
                        .resource_mut::<Assets<ArrayMaterial>>()
                        .add(ArrayMaterial {
                            base: StandardMaterial {
                                alpha_mode,
                                ..default()
                            },
                            extension: ArraySurface {
                                array: array.clone(),
                            },
                        });
                app.world_mut().spawn((
                    Mesh3d(quad.clone()),
                    MeshMaterial3d(material),
                    Transform::from_xyz(x, -0.5, 0.0),
                ));
            }
        }
        app.world_mut().spawn((
            DirectionalLight {
                illuminance: 10_000.0,
                ..default()
            },
            Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        let mut image = Image::new_target_texture(
            128,
            64,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            None,
        );
        image.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
        let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
        app.world_mut().spawn((
            Camera3d::default(),
            // Two world units high at z=0, exactly eight pixels per texel.
            Projection::Perspective(PerspectiveProjection {
                fov: 2. * (1.0_f32 / 2.6).atan(),
                ..default()
            }),
            bevy::camera::RenderTarget::from(image.clone()),
            bevy::core_pipeline::prepass::DepthPrepass,
            Msaa::Off,
            Transform::from_xyz(0.0, 0.0, 2.6).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        for _ in 0..20 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if ordinary {
            // Same extent on reload. The second layer and every mip must change.
            let arrays = app.world().resource::<TextureArrays>();
            let stack = arrays.stacks.values().next().unwrap();
            assert!(stack.filled);
            let source = stack.sources[1].id();
            assert!(arrays.tiles.contains_key(&source));
            app.world_mut()
                .resource_mut::<Assets<Image>>()
                .get_mut(source)
                .unwrap()
                .data = Some(checker);
        } else {
            let filled = from_bytes(size, size, 1, checker);
            *app.world_mut()
                .resource_mut::<Assets<Image>>()
                .get_mut(array.id())
                .unwrap() = filled;
            prepare_again(
                &mut app.world_mut().resource_mut::<Assets<ArrayMaterial>>(),
                array.id(),
            );
        }
        let pixels = Arc::new(Mutex::new(Vec::new()));
        let result = pixels.clone();
        app.world_mut().spawn(Readback::texture(image)).observe(
            move |event: On<ReadbackComplete>| {
                *result.lock().unwrap() = event.data.clone();
            },
        );
        for _ in 0..30 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let cache = app
            .get_sub_app(bevy::render::RenderApp)
            .unwrap()
            .world()
            .resource::<bevy::render::render_resource::PipelineCache>();
        for pipeline in cache.pipelines() {
            if let bevy::render::render_resource::CachedPipelineState::Err(error) = &pipeline.state
            {
                panic!("array pipeline: {error:?}");
            }
        }
        if ordinary {
            std::fs::remove_file(path).unwrap();
            std::fs::remove_file(guard).unwrap();
        }

        pixels.lock().unwrap().clone()
    }

    #[cfg(feature = "plugins")]
    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn repeated_tiles_have_sharp_edges_beside_a_smooth_copy() {
        let pixels = render_filled_arrays(true, 2);
        let row = |start, y: usize| {
            (start..start + 24)
                .map(|x: usize| {
                    let i = (y * 128 + x) * 4;
                    i16::from(pixels[i]) - i16::from(pixels[i + 2])
                })
                .collect::<Vec<_>>()
        };
        let tile = row(34, 27);
        let smooth = row(70, 27);
        assert!(tile.iter().all(|c| c.abs() > 60), "{tile:?}");
        assert_eq!(
            tile.windows(2)
                .filter(|p| p[0].signum() != p[1].signum())
                .count(),
            3,
            "{tile:?}"
        );
        // The flush insert and its host must continue the top row's checker.
        for start in [34, 70] {
            let inset = row(start, 43);
            assert!(inset.iter().all(|c| c.abs() > 60), "{inset:?}");
            let signs = |line: &[i16]| line.iter().map(|c| c.signum()).collect::<Vec<_>>();
            assert_eq!(signs(&inset), signs(&tile));
        }
        assert!(smooth.iter().any(|c| c.abs() < 50), "{smooth:?}");
        assert!(smooth.iter().any(|c| c.abs() > 60), "{smooth:?}");
    }

    #[cfg(feature = "plugins")]
    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn minified_tiles_and_inserts_average_the_checker_on_both_materials() {
        let pixels = render_filled_arrays(true, 94);
        let spread = |x0: usize, y: usize| {
            (x0..x0 + 24)
                .map(|x| {
                    let i = (y * 128 + x) * 4;
                    i16::from(pixels[i]) - i16::from(pixels[i + 2])
                })
                .collect::<Vec<_>>()
        };
        let smooth = spread(70, 27);
        assert!(
            smooth.iter().any(|n| n.abs() > 45),
            "smooth control: {smooth:?}"
        );
        for (x, y) in [(34, 27), (34, 43), (70, 43)] {
            let row = spread(x, y);
            assert!(row.iter().all(|n| n.abs() < 30), "{x},{y}: {row:?}");
            for col in x..x + 24 {
                let i = (y * 128 + col) * 4;
                assert!(
                    pixels[i] > pixels[i + 1].saturating_add(20),
                    "missing surface at {col},{y}"
                );
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn opaque_and_cutout_faces_show_the_filled_array() {
        let pixels = render_filled_arrays(false, 2);
        assert_eq!(pixels.len(), 128 * 64 * 4);
        // Each half holds one quad: both must show red and blue texels.
        for (name, xs) in [("opaque", 0..64), ("cutout", 64..128)] {
            let (mut red, mut blue) = (0, 0);
            for y in 0..64 {
                for x in xs.clone() {
                    let p: Vec<u16> = pixels[(y * 128 + x) * 4..(y * 128 + x) * 4 + 3]
                        .iter()
                        .map(|&c| u16::from(c))
                        .collect();
                    if p[0] > p[2] + 60 {
                        red += 1;
                    } else if p[2] > p[0] + 60 {
                        blue += 1;
                    }
                }
            }
            assert!(
                red > 50 && blue > 50,
                "{name} quad: {red} red, {blue} blue texels"
            );
        }
    }
}
