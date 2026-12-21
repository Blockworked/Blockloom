//! Placement preview and game mode shortcut.
use blockloom_engine::bevy::{light::NotShadowCaster, prelude::*, transform::TransformSystems};
use std::cell::Cell;

#[derive(Clone, Copy)]
pub(super) struct Ghost {
    pub previous: [f32; 3],
    pub current: [f32; 3],
    pub from: Quat,
    pub to: Quat,
}
impl Ghost {
    pub fn fixed(p: [f32; 3]) -> Self {
        Self {
            previous: p,
            current: p,
            from: Quat::IDENTITY,
            to: Quat::IDENTITY,
        }
    }
    fn transform(self, t: f32) -> Transform {
        let p = Vec3::from_array(self.previous).lerp(Vec3::from_array(self.current), t);
        Transform::from_translation(p).with_rotation(self.from.slerp(self.to, t))
    }
}

thread_local! {
    // Centre of the cell a placed block would fill, or None to hide the ghost.
    static GHOST: Cell<Option<Ghost>> = const { Cell::new(None) };
}
pub(super) fn show_ghost(at: Option<Ghost>) {
    GHOST.set(at);
}
pub(super) fn install(app: &mut App) {
    if app.world().contains_resource::<Assets<StandardMaterial>>() {
        app.add_systems(PostUpdate, ghost.before(TransformSystems::Propagate));
    }
}
fn ghost(world: &mut World, mut cube: Local<Option<Entity>>) {
    if !super::ACTIVE.get() {
        return;
    }
    let at = GHOST
        .get()
        .map(|g| g.transform(world.resource::<Time<Fixed>>().overstep_fraction()));
    let visibility = if at.is_some() {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    if let Some(e) = *cube
        && let Ok(mut entity) = world.get_entity_mut(e)
    {
        if let Some(pose) = at
            && let Some(mut transform) = entity.get_mut::<Transform>()
        {
            transform.set_if_neq(pose);
        }
        if let Some(mut state) = entity.get_mut::<Visibility>() {
            state.set_if_neq(visibility);
        }
        return;
    }
    let Some(pose) = at else {
        return;
    };
    let mesh = world
        .resource_mut::<Assets<Mesh>>()
        .add(Cuboid::new(1.006, 1.006, 1.006));
    let paint = world
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial {
            base_color: Color::srgba(0.66, 0.8, 0.97, 0.28),
            alpha_mode: AlphaMode::Blend,
            unlit: true,
            ..default()
        });
    *cube = Some(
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

/// True when F3 is held as the game mode key is tapped.
pub(super) fn mode_chord(held_f3: bool, tapped: bool) -> bool {
    held_f3 && tapped
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mode_chord_needs_f3() {
        assert!(mode_chord(true, true));
        assert!(!mode_chord(false, true));
        assert!(!mode_chord(true, false));
    }
}
