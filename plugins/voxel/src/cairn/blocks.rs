//! One packed word per corner. Depth and color use the same handoff pattern.
use blockloom_engine::bevy::{
    self,
    mesh::{MeshVertexAttribute, MeshVertexBufferLayoutRef},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError, VertexFormat,
    },
    shader::ShaderRef,
};
use blockloom_engine::bevy::{
    asset as bevy_asset, ecs as bevy_ecs, image as bevy_image, reflect as bevy_reflect,
    render as bevy_render,
};
pub(super) type Blocks = ExtendedMaterial<StandardMaterial, Highlands>;
pub(super) const CORNER: MeshVertexAttribute =
    MeshVertexAttribute::new("CairnCorner", 100617343, VertexFormat::Uint32);

pub(super) fn fallback_leaves() -> Vec<u8> {
    include_str!("leaves.txt")
        .lines()
        .flat_map(str::bytes)
        .flat_map(|p| match p {
            b'.' => [187, 187, 187, 0],
            b'+' => [202, 202, 202, 255],
            _ => [255; 4],
        })
        .collect()
}

// Average the covered samples only, so transparent black never bleeds into a crown.
fn mip_chain(original: &[u8]) -> Vec<u8> {
    let mut all = Vec::with_capacity(original.len() / 1024 * 1364);
    for layer in original.chunks_exact(1024) {
        let mut data = layer.to_vec();
        let mut start = 0;
        for width in [16, 8, 4, 2] {
            let next = data.len();
            for y in (0..width).step_by(2) {
                for x in (0..width).step_by(2) {
                    let mut rgba = [0u32; 4];
                    for offset in [0, 1, width, width + 1] {
                        let i = start + 4 * (x + y * width + offset);
                        let a = u32::from(data[i + 3]);
                        for c in 0..3 {
                            rgba[c] += u32::from(data[i + c]) * a;
                        }
                        rgba[3] += a;
                    }
                    for channel in &rgba[..3] {
                        data.push((*channel / rgba[3].max(1)) as u8);
                    }
                    data.push((rgba[3] / 4) as u8);
                }
            }
            start = next;
        }
        all.extend(data);
    }
    all
}

pub(super) fn texture(world: &mut World, pixels: Vec<u8>, layers: u32) -> Handle<Image> {
    use bevy::{
        asset::RenderAssetUsages,
        image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
        render::render_resource::{Extent3d, TextureDimension, TextureFormat},
    };
    let mut image = Image::new(
        Extent3d {
            width: 16,
            height: 16,
            depth_or_array_layers: layers,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.data = Some(mip_chain(image.data.as_deref().unwrap()));
    image.texture_descriptor.mip_level_count = 5;
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Nearest,
        ..ImageSamplerDescriptor::linear()
    });
    world.resource_mut::<Assets<Image>>().add(image)
}

pub(super) fn install(app: &mut App) {
    bevy::asset::embedded_asset!(app, "blocks.wesl");
    app.add_plugins(MaterialPlugin::<Blocks>::default());
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub(super) struct Highlands {
    #[uniform(100)]
    pub colors: [Vec4; 64],
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    pub tiles: Handle<Image>,
    #[uniform(103)]
    pub grid: IVec4,
    #[uniform(104)]
    pub texels: f32,
}

impl MaterialExtension for Highlands {
    fn vertex_shader() -> ShaderRef {
        ShaderRef::Path(
            bevy::asset::AssetPath::from_path_buf(bevy::asset::embedded_path!("blocks.wesl"))
                .with_source("embedded"),
        )
    }
    fn fragment_shader() -> ShaderRef {
        Self::vertex_shader()
    }
    fn prepass_vertex_shader() -> ShaderRef {
        Self::vertex_shader()
    }
    fn prepass_fragment_shader() -> ShaderRef {
        Self::vertex_shader()
    }
    fn deferred_fragment_shader() -> ShaderRef {
        Self::vertex_shader()
    }
    fn deferred_vertex_shader() -> ShaderRef {
        Self::vertex_shader()
    }
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[CORNER.at_shader_location(0)])?];
        for def in [
            "VERTEX_POSITIONS",
            "VERTEX_NORMALS",
            "VERTEX_COLORS",
            "VERTEX_UVS",
            "VERTEX_UVS_A",
            "VERTEX_UVS_B",
            "VISIBILITY_RANGE_DITHER",
        ] {
            descriptor.vertex.shader_defs.push(def.into());
            if let Some(f) = &mut descriptor.fragment {
                f.shader_defs.push(def.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn foliage_mips_keep_coverage_and_exclude_transparent_rgb() {
        let mut pixels = [30, 95, 53, 255, 255, 255, 255, 0].repeat(128);
        pixels.extend([72, 68, 67, 255].repeat(256));
        let data = mip_chain(&pixels);
        let layer = (256 + 64 + 16 + 4 + 1) * 4;
        assert_eq!(data.len(), layer * 2);
        for texel in data[1024..layer].chunks_exact(4) {
            assert_eq!(texel, [30, 95, 53, 127]);
        }
        assert_eq!(&data[layer * 2 - 4..], [72, 68, 67, 255]);
    }
}
