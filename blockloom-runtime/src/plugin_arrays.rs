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

pub type ArrayMaterial = ExtendedMaterial<StandardMaterial, ArraySurface>;

pub fn register(app: &mut App) {
    bevy::asset::embedded_asset!(app, "shaders/plugin_arrays.wesl");
    app.add_plugins(MaterialPlugin::<ArrayMaterial>::default())
        .init_resource::<TextureArrays>()
        .add_systems(Update, fill_arrays);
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
}

struct Stack {
    sources: Vec<Handle<Image>>,
    array: Handle<Image>,
    filled: bool,
}

impl TextureArrays {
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
    // Block textures are pixel art that repeats across merged faces.
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Nearest,
        min_filter: ImageFilterMode::Nearest,
        ..default()
    });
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

/// Fill each array once its sources have all settled, at the largest
/// source's size.
fn fill_arrays(
    mut arrays: ResMut<TextureArrays>,
    server: Option<Res<AssetServer>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: Option<ResMut<Assets<ArrayMaterial>>>,
) {
    let Some(server) = server else {
        return;
    };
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
        let (w, h) = stack
            .sources
            .iter()
            .filter_map(|s| images.get(s.id()))
            .map(|i| (i.width(), i.height()))
            .max()
            .unwrap_or((1, 1));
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
mod tests {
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

    /// Draws an opaque and a cutout quad with array materials made while the
    /// array is still white, fills the array the way `fill_arrays` does, and
    /// returns the frame's pixels.
    fn render_filled_arrays() -> Vec<u8> {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::{Indices, PrimitiveTopology};
        use bevy::render::gpu_readback::{Readback, ReadbackComplete};
        use std::sync::{Arc, Mutex};
        let mut app = App::new();
        app.add_plugins(
            DefaultPlugins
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
        while app.plugins_state() == bevy::app::PluginsState::Adding {
            bevy::tasks::tick_global_task_pools_on_main_thread();
        }
        app.finish();
        app.cleanup();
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
            bevy::camera::RenderTarget::from(image.clone()),
            bevy::core_pipeline::prepass::DepthPrepass,
            Msaa::Off,
            Transform::from_xyz(0.0, 0.0, 2.6).looking_at(Vec3::ZERO, Vec3::Y),
        ));
        for _ in 0..20 {
            app.update();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // The sources settle: the array becomes a red and blue checker.
        let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        let checker = [red, blue, blue, red].concat();
        let filled = from_bytes(2, 2, 1, checker);
        *app.world_mut()
            .resource_mut::<Assets<Image>>()
            .get_mut(array.id())
            .unwrap() = filled;
        prepare_again(
            &mut app.world_mut().resource_mut::<Assets<ArrayMaterial>>(),
            array.id(),
        );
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
        let pixels = pixels.lock().unwrap().clone();
        pixels
    }

    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn opaque_and_cutout_faces_show_the_filled_array() {
        let pixels = render_filled_arrays();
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
