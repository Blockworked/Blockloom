// CPU-readable RGBA maps packed into one storage binding. Offsets are in texels.
use bevy::{prelude::*, render::render_resource::TextureFormat};
use std::{collections::HashMap, sync::Arc};

#[derive(Default)]
pub(super) struct Atlas {
    offsets: HashMap<AssetId<Image>, f32>,
    pub pixels: Arc<Vec<u32>>,
}

impl Atlas {
    pub fn invalidate(&mut self, events: &mut MessageReader<AssetEvent<Image>>) {
        for event in events.read() {
            if let AssetEvent::Removed { id } | AssetEvent::Modified { id } = event
                && self.offsets.contains_key(id)
            {
                *self = default();
            }
        }
    }

    pub fn map(&mut self, images: &Assets<Image>, handle: Option<&Handle<Image>>) -> f32 {
        let Some(handle) = handle else {
            return 0.;
        };
        let id = handle.id();
        if let Some(&index) = self.offsets.get(&id) {
            return index;
        }
        let Some(image) = images.get(id) else {
            return 0.;
        };
        let Some(bytes) = &image.data else {
            return 0.;
        };
        let size = image.size();
        let count = size.x as usize * size.y as usize;
        let srgb = match image.texture_descriptor.format {
            TextureFormat::Rgba8Unorm => false,
            TextureFormat::Rgba8UnormSrgb => true,
            _ => return 0.,
        };
        if count == 0 || count > bytes.len() / 4 || self.pixels.len() + count + 4 >= 1 << 24 {
            return 0.;
        }
        let pixels = Arc::make_mut(&mut self.pixels);
        if pixels.is_empty() {
            pixels.push(0);
        }
        let index = pixels.len() as f32;
        pixels.extend([size.x, size.y, srgb as u32]);
        pixels.extend(
            bytes.as_chunks::<4>().0[..count]
                .iter()
                .copied()
                .map(u32::from_le_bytes),
        );
        self.offsets.insert(id, index);
        index
    }
}
