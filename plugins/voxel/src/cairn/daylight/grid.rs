//! Rotate each shadow grid about the visible part of its cascade.
use super::*;
use blockloom_engine::bevy::ecs as bevy_ecs;
use blockloom_engine::bevy::light::{
    CascadeShadowConfig, Cascades, SimulationLightSystems, cascade::Cascade,
};

pub(super) fn install(app: &mut App) {
    app.init_resource::<Active>();
    app.add_systems(Update, |world: &mut World| {
        world.resource_mut::<Active>().0 = super::super::ACTIVE.get();
    });
    app.add_systems(
        PostUpdate,
        stabilize
            .run_if(|active: Res<Active>| active.0)
            .after(SimulationLightSystems::UpdateDirectionalLightCascades)
            .before(SimulationLightSystems::UpdateLightFrusta),
    );
}

#[derive(Resource, Default)]
struct Active(bool);

#[derive(Default)]
struct History {
    pair: Option<(Entity, Entity)>,
    grids: Vec<Grid>,
}

fn stabilize(
    eyes: Query<&GlobalTransform, With<WorldCamera>>,
    mut lights: Query<(
        Entity,
        &DirectionalLight,
        &CascadeShadowConfig,
        &mut Cascades,
    )>,
    mut history: Local<History>,
) {
    for (light, sun, config, mut cascades) in &mut lights {
        if !sun.shadow_maps_enabled {
            continue;
        }
        for (&view, slices) in &mut cascades.cascades {
            let Ok(eye) = eyes.get(view) else { continue };
            if history.pair != Some((light, view)) {
                history.pair = Some((light, view));
                history.grids.clear();
            }
            history.grids.resize_with(slices.len(), Grid::default);
            let mut near = config.minimum_distance;
            for ((grid, slice), &far) in history.grids.iter_mut().zip(slices).zip(&config.bounds) {
                let focus = eye.translation() + eye.forward() * (0.5 * (near + far));
                grid.align(slice, focus);
                near = far * (1.0 - config.overlap_proportion);
            }
            return;
        }
    }
    history.pair = None;
}

#[derive(Default)]
struct Grid {
    axes: [Vec3; 2],
    phase: Vec2,
    pitch: f32,
}

impl Grid {
    fn align(&mut self, slice: &mut Cascade, focus: Vec3) {
        let world = &mut slice.world_from_cascade;
        let axes = [world.x_axis.truncate(), world.y_axis.truncate()];
        let pitch = slice.texel_size;
        if self.pitch == pitch && pitch > 0.0 {
            // Only follow rotation. Walking or panning with a fixed sun must leave
            // the shadow samples on the same world texels.
            let advance = Vec2::new(
                (axes[0] - self.axes[0]).dot(focus),
                (axes[1] - self.axes[1]).dot(focus),
            );
            let shift = self.phase + advance;
            self.phase = shift - (shift / pitch).round() * pitch;
        } else {
            self.phase = Vec2::ZERO;
        }
        self.axes = axes;
        self.pitch = pitch;
        // Culling, shadow rasterization and shadow lookup need the same origin.
        world.w_axis += world.x_axis * self.phase.x + world.y_axis * self.phase.y;
        slice.clip_from_world.w_axis -= slice.clip_from_cascade.x_axis * self.phase.x
            + slice.clip_from_cascade.y_axis * self.phase.y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(turn: f32, origin: Vec3, pitch: f32) -> Cascade {
        let rotation = Quat::from_rotation_y(turn) * Quat::from_rotation_x(0.86);
        let world = Mat4::from_rotation_translation(rotation, rotation * origin);
        let clip = Mat4::from_scale(Vec3::new(2. / (2048. * pitch), 2. / (2048. * pitch), 0.01));
        Cascade {
            world_from_cascade: world,
            clip_from_cascade: clip,
            clip_from_world: clip * world.inverse(),
            texel_size: pitch,
        }
    }

    #[test]
    fn sun_motion_preserves_texel_phase_at_altitude() {
        let mut grid = Grid::default();
        let focus = Vec3::new(1340., 1730., -830.);
        let mut previous = None;
        for i in 0..120 {
            let mut c = slice(0.6 + i as f32 * 0.00009, Vec3::X * i as f32 * 0.125, 0.125);
            grid.align(&mut c, focus);
            let uv = c.clip_from_world.transform_point3(focus).truncate() * 1024.;
            if let Some(prev) = previous {
                let delta: Vec2 = uv - prev;
                assert!((delta - delta.round()).length() < 0.015);
            }
            previous = Some(uv);
            assert!(grid.phase.abs().max_element() <= c.texel_size * 0.5);
            let identity = c.clip_from_world * c.world_from_cascade;
            assert!(identity.abs_diff_eq(c.clip_from_cascade, 1e-5));
        }
    }

    #[test]
    fn turning_the_camera_does_not_drag_shadows_and_resizing_resets_the_grid() {
        let mut grid = Grid::default();
        grid.align(&mut slice(0., Vec3::ZERO, 0.25), Vec3::ZERO);
        grid.align(&mut slice(0.001, Vec3::ZERO, 0.25), Vec3::Z * 95.);
        let phase = grid.phase;
        assert!(phase.length() > 0.01);
        grid.align(&mut slice(0.001, Vec3::X, 0.25), Vec3::X * 300.);
        assert_eq!(phase, grid.phase);
        grid.align(&mut slice(0.001, Vec3::X, 0.5), Vec3::X * 300.);
        assert_eq!(grid.phase, Vec2::ZERO);
    }
}
