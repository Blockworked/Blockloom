//! One set of the sun's shadow maps for both eyes. They stand a few
//! centimetres apart, so a second set would draw the same shadows again.

use bevy::light::cascade::Cascade;
use bevy::light::{
    CascadeShadowConfig, Cascades, DirectionalLightShadowMap, SimulationLightSystems,
    update_directional_light_frusta,
};
use bevy::math::Vec3A;
use bevy::pbr::SharedSunShadows;
use bevy::prelude::*;
use bevy::render::extract_component::ExtractComponentPlugin;
use bevy_mod_xr::camera::XrCamera;

pub fn register(app: &mut App) {
    app.add_plugins(ExtractComponentPlugin::<SharedSunShadows>::default())
        .add_systems(
            PostUpdate,
            fit_both
                .after(SimulationLightSystems::UpdateDirectionalLightCascades)
                .before(update_directional_light_frusta),
        );
}

/// Makes the left eye's cascades cover what the right eye sees too, and has the
/// right eye read them instead of drawing its own.
fn fit_both(
    mut commands: Commands,
    map: Res<DirectionalLightShadowMap>,
    eyes: Query<(
        Entity,
        &XrCamera,
        &GlobalTransform,
        &Projection,
        &Camera,
        Option<&SharedSunShadows>,
    )>,
    mut suns: Query<(
        &GlobalTransform,
        &DirectionalLight,
        &CascadeShadowConfig,
        &mut Cascades,
    )>,
) {
    let eye = |index| eyes.iter().find(|(_, eye, ..)| eye.0 == index);
    let (Some(left), Some(right)) = (eye(0), eye(1)) else {
        return;
    };
    if right.5.map(|shares| shares.0) != Some(left.0) {
        commands.entity(right.0).insert(SharedSunShadows(left.0));
    }
    if !left.4.is_active {
        return;
    }
    let from_left = left.2.affine().inverse();
    let left_from_right = from_left * right.2.affine();
    for (sun, light, config, mut cascades) in &mut suns {
        if !light.shadow_maps_enabled {
            continue;
        }
        let mut near = config.minimum_distance;
        let both = config.bounds.iter().map(|&far| {
            let mut corners = [Vec3A::ZERO; 16];
            corners[..8].copy_from_slice(&left.3.get_frustum_corners(-near, -far));
            for (to, at) in corners[8..]
                .iter_mut()
                .zip(right.3.get_frustum_corners(-near, -far))
            {
                *to = left_from_right.transform_point3a(at);
            }
            near = far * (1.0 - config.overlap_proportion);
            cover(corners, map.size as f32, sun.rotation(), left.2)
        });
        let both = both.collect();
        cascades.cascades.remove(&right.0);
        cascades.cascades.insert(left.0, both);
    }
}

/// The cascade that covers these corners of the left eye's space, by Bevy's
/// rules for one that stays still as the player looks around: a whole number of
/// metres across, moved by whole texels.
fn cover(corners: [Vec3A; 16], texels: f32, sun: Quat, eye: &GlobalTransform) -> Cascade {
    let world_from_light = Mat4::from_quat(sun);
    let light_from_world = world_from_light.transpose();
    let light_from_eye = light_from_world * eye.to_matrix();
    let mut min = Vec3A::MAX;
    let mut max = Vec3A::MIN;
    let mut across = 0.0f32;
    for (index, corner) in corners.iter().enumerate() {
        let at = light_from_eye.transform_point3a(*corner);
        min = min.min(at);
        max = max.max(at);
        for other in &corners[index + 1..] {
            across = across.max(corner.distance_squared(*other));
        }
    }
    // Two eyes measured a hair differently each frame mustn't tip it over.
    let across = (across.sqrt() - 1e-3).ceil().max(1.0);
    let texel = across / texels;
    let center = Vec3A::new(
        (0.5 * (min.x + max.x) / texel).floor() * texel,
        (0.5 * (min.y + max.y) / texel).floor() * texel,
        max.z,
    );
    let cascade_from_world = Mat4::from_cols(
        light_from_world.x_axis,
        light_from_world.y_axis,
        light_from_world.z_axis,
        (-center).extend(1.0),
    );
    let clip_from_cascade = Mat4::from_cols(
        Vec4::new(2.0 / across, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 2.0 / across, 0.0, 0.0),
        Vec4::new(0.0, 0.0, (max.z - min.z).recip(), 0.0),
        Vec4::new(0.0, 0.0, 1.0, 1.0),
    );
    Cascade {
        world_from_cascade: Mat4::from_cols(
            world_from_light.x_axis,
            world_from_light.y_axis,
            world_from_light.z_axis,
            world_from_light * center.extend(1.0),
        ),
        clip_from_cascade,
        clip_from_world: clip_from_cascade * cascade_from_world,
        texel_size: texel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::camera::CameraProjection;

    fn eyes(cant: f32) -> [(GlobalTransform, PerspectiveProjection); 2] {
        let head =
            Transform::from_xyz(3.0, 1.7, -8.0).looking_to(Vec3::new(1.0, -0.4, 0.3), Vec3::Y);
        [-1.0, 1.0].map(|side| {
            let eye = Transform::from_xyz(0.032 * side, 0.0, 0.0)
                .with_rotation(Quat::from_rotation_y(-cant * side));
            (
                GlobalTransform::from(head * eye),
                PerspectiveProjection {
                    fov: 1.7,
                    aspect_ratio: 1.0,
                    ..default()
                },
            )
        })
    }

    #[test]
    fn one_cascade_holds_all_that_both_eyes_see() {
        // Some headsets turn each screen outwards a little.
        for cant in [0.0, 0.17] {
            let [left, right] = eyes(cant);
            let sun = Quat::from_euler(EulerRot::YXZ, 0.7, -1.0, 0.0);
            let into_left = left.0.affine().inverse() * right.0.affine();
            let mut corners = [Vec3A::ZERO; 16];
            corners[..8].copy_from_slice(&left.1.get_frustum_corners(-0.1, -12.0));
            for (to, at) in corners[8..]
                .iter_mut()
                .zip(right.1.get_frustum_corners(-0.1, -12.0))
            {
                *to = into_left.transform_point3a(at);
            }
            let cascade = cover(corners, 2048.0, sun, &left.0);
            for (eye, lens) in [left, right] {
                for corner in lens.get_frustum_corners(-0.1, -12.0) {
                    let at = cascade
                        .clip_from_world
                        .project_point3(eye.affine().transform_point3a(corner).into());
                    assert!(at.x.abs() <= 1.001 && at.y.abs() <= 1.001, "{at}");
                    assert!((-1e-4..=1.0001).contains(&at.z), "{at}");
                }
            }
        }
    }
}
