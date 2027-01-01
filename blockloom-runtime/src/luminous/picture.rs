//! The pictures the shader finds each region's edge in, one image a body with a
//! layer an event. A small one is made at once, so nothing waits to be seen,
//! and the full one follows from a task when the small one is too coarse.

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use blockloom_core::luminous::Shape;
use std::collections::HashMap;
use std::sync::Arc;

/// Pixels across the one made at once.
const QUICK: usize = 512;

struct Kept {
    of: Vec<Arc<Shape>>,
    image: Handle<Image>,
    finer: Option<Task<Image>>,
}

#[derive(Resource, Default)]
pub(super) struct Pictures(HashMap<String, Kept>);

impl Pictures {
    /// The picture of a body's events, as fine as it is by now.
    pub(super) fn of(
        &mut self,
        body: &str,
        shapes: &[Arc<Shape>],
        images: &mut Assets<Image>,
    ) -> Option<Handle<Image>> {
        if shapes.is_empty() {
            self.0.remove(body);
            return None;
        }
        let same = |kept: &Kept| {
            kept.of.len() == shapes.len()
                && (kept.of.iter().zip(shapes)).all(|(a, b)| Arc::ptr_eq(a, b))
        };
        if !self.0.get(body).is_some_and(same) {
            let width = (shapes.iter().map(|s| s.region.picture_width())).max();
            let width = width.unwrap_or(QUICK);
            let image = images.add(draw(shapes, QUICK));
            let finer = (width > QUICK).then(|| {
                let shapes = shapes.to_vec();
                AsyncComputeTaskPool::get().spawn(async move { draw(&shapes, width) })
            });
            let of = shapes.to_vec();
            self.0.insert(body.to_string(), Kept { of, image, finer });
        }
        let kept = self.0.get_mut(body)?;
        if let Some(task) = &mut kept.finer
            && let Some(image) = block_on(poll_once(task))
        {
            kept.image = images.add(image);
            kept.finer = None;
        }
        Some(kept.image.clone())
    }
}

fn draw(shapes: &[Arc<Shape>], width: usize) -> Image {
    let mut data = Vec::with_capacity(width * width / 2 * 4 * shapes.len());
    for shape in shapes {
        for near in shape.region.picture(width) {
            for v in near {
                data.extend(half::f16::from_f32(v).to_le_bytes());
            }
        }
    }
    let size = Extent3d {
        width: width as u32,
        height: width as u32 / 2,
        depth_or_array_layers: shapes.len() as u32,
    };
    let mut image = Image::new(
        size,
        TextureDimension::D2,
        data,
        TextureFormat::Rg16Float,
        RenderAssetUsages::RENDER_WORLD,
    );
    // One layer is still an array of them.
    image.texture_view_descriptor = Some(bevy::render::render_resource::TextureViewDescriptor {
        dimension: Some(bevy::render::render_resource::TextureViewDimension::D2Array),
        ..default()
    });
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        // Round the back it goes on where it began.
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::ClampToEdge,
        ..ImageSamplerDescriptor::linear()
    });
    image
}
