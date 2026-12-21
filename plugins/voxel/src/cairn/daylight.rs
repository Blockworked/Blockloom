//! The director handles air, clouds, light and stars. Put a square at its sun.
use blockloom_engine::{
    WorldCamera,
    bevy::{light::NotShadowCaster, prelude::*, transform::TransformSystems},
};

mod grid;

pub(super) const MORNING: f64 = 9.5;
pub(super) fn morning() -> f64 {
    MORNING
}
pub(super) fn parse(value: &str) -> Option<f64> {
    match value {
        "sunrise" | "dawn" => Some(6.4),
        "day" | "morning" => Some(MORNING),
        "noon" => Some(12.),
        "sunset" | "dusk" => Some(17.6),
        "night" | "midnight" => Some(0.),
        _ => value.parse::<f64>().ok().filter(|v| (0.0..24.).contains(v)),
    }
}
pub(super) fn install(app: &mut App) {
    if app.world().contains_resource::<Assets<StandardMaterial>>() {
        grid::install(app);
        app.add_systems(PostUpdate, sun.before(TransformSystems::Propagate));
    }
}
fn sun(world: &mut World, mut square: Local<Option<Entity>>) {
    if !super::ACTIVE.get() {
        if let Some(e) = square.take() {
            world.despawn(e);
        }
        return;
    }
    let Some(eye) = world
        .query_filtered::<&Transform, With<WorldCamera>>()
        .iter(world)
        .next()
        .map(|v| v.translation)
    else {
        return;
    };
    let Some(dir) = world
        .query_filtered::<&Transform, With<DirectionalLight>>()
        .iter(world)
        .next()
        .map(|v| *v.back())
    else {
        return;
    };
    let pose = Transform::from_translation(eye + dir * 3500.).looking_at(eye, Vec3::Y);
    let visibility = if dir.y > -0.045 {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    if let Some(e) = *square
        && let Ok(mut entity) = world.get_entity_mut(e)
    {
        entity.insert((pose, visibility));
    } else {
        let mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Rectangle::new(320., 320.));
        let paint = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                unlit: true,
                fog_enabled: false,
                cull_mode: None,
                base_color: Color::linear_rgb(8900., 6560., 3650.),
                ..default()
            });
        *square = Some(
            world
                .spawn((
                    Mesh3d(mesh),
                    MeshMaterial3d(paint),
                    NotShadowCaster,
                    pose,
                    visibility,
                ))
                .id(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_commands_are_bounded() {
        assert_eq!(parse("sunset"), Some(17.6));
        assert_eq!(parse("23.5"), Some(23.5));
        for hour in ["NaN", "24", "-1", "inf"] {
            assert!(parse(hour).is_none());
        }
    }
}
