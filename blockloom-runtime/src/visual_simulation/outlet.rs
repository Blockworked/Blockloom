//! One owned Bevy image. The renderer never borrows compute scratch or map memory.

use super::*;
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

pub(super) struct Outlet {
    entity: Entity,
    image: Handle<Image>,
}

pub(super) fn retire(outlet: &mut Option<Outlet>, commands: &mut Commands) {
    if let Some(old) = outlet.take()
        && let Ok(mut entity) = commands.get_entity(old.entity)
    {
        entity.try_despawn();
    }
}

pub(super) fn pixels(plan: &Plan, words: &[u32]) -> (u32, u32, Vec<u8>) {
    match plan.shape {
        Shape::Grid { width, height } => {
            let data = words.iter().flat_map(|&v| plan.color(v)).collect();
            (width, height, data)
        }
        Shape::Particles { .. } => {
            const WIDTH: usize = 640;
            const HEIGHT: usize = 360;
            let mut data = vec![0u8; WIDTH * HEIGHT * 4];
            for &word in words {
                let x = ((word as usize & 65535) * WIDTH) >> 16;
                let y = ((word as usize >> 16) * HEIGHT) >> 16;
                for j in y.saturating_sub(2)..=(y + 2).min(HEIGHT - 1) {
                    for i in x.saturating_sub(2)..=(x + 2).min(WIDTH - 1) {
                        let distance = x.abs_diff(i).pow(2) + y.abs_diff(j).pow(2);
                        let alpha = match distance {
                            0..=1 => 255,
                            2 => 144,
                            4..=5 => 48,
                            _ => continue,
                        };
                        let at = (j * WIDTH + i) * 4;
                        if alpha > data[at + 3] {
                            data[at..at + 4].copy_from_slice(&[255, 234, 128, alpha]);
                        }
                    }
                }
            }
            (WIDTH as u32, HEIGHT as u32, data)
        }
    }
}

pub(super) fn publish(
    outlet: &mut Option<Outlet>,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    is_3d: bool,
    plan: &Plan,
    words: &[u32],
) {
    let (width, height, data) = pixels(plan, words);
    if let Some(old) = outlet
        && commands.get_entity(old.entity).is_ok()
        && let Some(mut image) = images.get_mut(&old.image)
    {
        image.data = Some(data);
        return;
    }
    retire(outlet, commands);
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        default(),
    );
    image.texture_descriptor.label = Some("simulation/outlet");
    image.sampler = bevy::image::ImageSampler::nearest();
    let image = images.add(image);
    let entity = if is_3d {
        commands
            .spawn((
                Mesh3d(meshes.add(Rectangle::new(6.4, 3.6))),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color_texture: Some(image.clone()),
                    unlit: true,
                    alpha_mode: AlphaMode::Blend,
                    ..default()
                })),
                NotShadowCaster,
                NotShadowReceiver,
            ))
            .id()
    } else {
        commands
            .spawn((
                Sprite {
                    image: image.clone(),
                    custom_size: Some(Vec2::new(640., 360.)),
                    ..default()
                },
                Transform::from_xyz(0., 0., -1.),
            ))
            .id()
    };
    *outlet = Some(Outlet { entity, image });
}
