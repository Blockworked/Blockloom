//! The Physics Debug view: Rapier's own debug renderer, switched by the scene
//! view's `physics` flags. Off draws nothing and costs nothing.

use crate::edit::SceneEditor;
use bevy::prelude::*;
use blockloom_protocol::PhysicsDebug;

macro_rules! sync_flags {
    ($rp:ident, $view:expr, $context:expr) => {{
        let view: PhysicsDebug = $view;
        if let Some(mut context) = $context {
            let mode = $rp::prelude::DebugRenderModeFlags {
                collider_shapes: view.shapes,
                collider_aabbs: view.aabbs,
                contacts: view.contacts,
                solver_contacts: false,
                impulse_joints: view.joints,
                multibody_joints: view.joints,
                rigid_body_axes: view.axes,
                soft_bodies: false,
                pseudo_normals: false,
                soft_volume_contacts: false,
                soft_body_stress: false,
            };
            let on = view.any();
            if context.enabled != on {
                context.enabled = on;
            }
            if context.mode != mode {
                context.mode = mode;
            }
        }
    }};
}

/// The timing and counts for this world's active physics dimension.
#[derive(Resource, Default)]
pub struct Stats {
    started: Option<web_time::Instant>,
    pub(crate) last_ms: f64,
    bodies: usize,
    active: usize,
    colliders: usize,
    joints: usize,
    /// Smoothed fixed-step cost, milliseconds.
    step_ms: f64,
}

/// The profiler rows: name and value.
pub fn metrics(s: &Stats) -> Vec<(&'static str, f64)> {
    if s.bodies + s.colliders + s.joints == 0 {
        return Vec::new();
    }
    vec![
        ("physics/bodies", s.bodies as f64),
        ("physics/active_bodies", s.active as f64),
        (
            "physics/sleeping_bodies",
            s.bodies.saturating_sub(s.active) as f64,
        ),
        ("physics/colliders", s.colliders as f64),
        ("physics/joints", s.joints as f64),
        ("physics/step_ms", s.step_ms),
    ]
}

macro_rules! counters {
    ($module:ident, $rp:ident) => {
        pub mod $module {
            use super::*;

            /// Marks the start of the physics step.
            pub fn begin(mut stats: ResMut<Stats>) {
                stats.started = Some(web_time::Instant::now());
            }

            /// Times the step and counts what is in it.
            pub fn end(
                mut s: ResMut<Stats>,
                bodies: Query<Option<&$rp::prelude::Sleeping>, With<$rp::prelude::RigidBody>>,
                colliders: Query<(), With<$rp::prelude::Collider>>,
                joints: Query<(), With<$rp::prelude::ImpulseJoint>>,
            ) {
                let Some(started) = s.started.take() else {
                    return;
                };
                s.last_ms = started.elapsed().as_secs_f64() * 1000.0;
                let total = bodies.iter().count();
                let active = bodies
                    .iter()
                    .filter(|sleep| sleep.is_none_or(|s| !s.sleeping))
                    .count();
                s.bodies = total;
                s.active = active;
                s.colliders = colliders.iter().count();
                s.joints = joints.iter().count();
                if s.step_ms == 0. {
                    s.step_ms = s.last_ms;
                } else {
                    s.step_ms += 0.1 * (s.last_ms - s.step_ms);
                }
            }
        }
    };
}

counters!(d3, bevy_rapier3d);
counters!(d2, bevy_rapier2d);

pub(crate) fn register_counters(app: &mut App) {
    app.init_resource::<Stats>();
    app.add_systems(
        FixedUpdate,
        (
            d3::begin
                .after(crate::world::SimulationSet)
                .before(bevy_rapier3d::prelude::PhysicsSet::SyncBackend)
                .run_if(crate::is_3d),
            d3::end
                .after(bevy_rapier3d::prelude::PhysicsSet::Writeback)
                .run_if(crate::is_3d),
            d2::begin
                .after(crate::world::SimulationSet)
                .before(bevy_rapier2d::prelude::PhysicsSet::SyncBackend)
                .run_if(crate::is_2d),
            d2::end
                .after(bevy_rapier2d::prelude::PhysicsSet::Writeback)
                .run_if(crate::is_2d),
        ),
    );
}

/// Copies the scene view's physics flags onto both dimensions' debug renderers.
pub fn sync(
    scene: Option<Res<SceneEditor>>,
    context_3d: Option<ResMut<bevy_rapier3d::render::DebugRenderContext>>,
    context_2d: Option<ResMut<bevy_rapier2d::render::DebugRenderContext>>,
) {
    let view = scene.map_or_else(PhysicsDebug::default, |s| s.view.physics);
    sync_flags!(bevy_rapier3d, view, context_3d);
    sync_flags!(bevy_rapier2d, view, context_2d);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_follow_the_active_dimension_and_stay_in_their_world() {
        use crate::{Dimension, Mode};
        use bevy_rapier2d::prelude as flat;
        use bevy_rapier3d::prelude as solid;

        let mut app = App::new();
        app.insert_resource(Dimension(Mode::ThreeD));
        register_counters(&mut app);
        app.configure_sets(
            FixedUpdate,
            (solid::PhysicsSet::SyncBackend, solid::PhysicsSet::Writeback).chain(),
        );
        app.configure_sets(
            FixedUpdate,
            (flat::PhysicsSet::SyncBackend, flat::PhysicsSet::Writeback).chain(),
        );
        app.world_mut().spawn(solid::RigidBody::Dynamic);
        app.world_mut().spawn(flat::RigidBody::Fixed);
        app.world_mut().spawn(flat::RigidBody::Dynamic);
        for (mode, count) in [(Mode::ThreeD, 1.), (Mode::TwoD, 2.), (Mode::ThreeD, 1.)] {
            app.world_mut().resource_mut::<Dimension>().0 = mode;
            app.world_mut().run_schedule(FixedUpdate);
            let counters = app.world().resource::<Stats>();
            assert!(counters.started.is_none() && counters.last_ms > 0.);
            assert!(metrics(counters).contains(&("physics/bodies", count)));
        }
        let mut second = App::new();
        register_counters(&mut second);
        assert!(metrics(second.world().resource::<Stats>()).is_empty());
    }

    #[test]
    fn nothing_on_means_nothing_drawn() {
        let mut view = PhysicsDebug::default();
        assert!(!view.any());
        view.joints = true;
        assert!(view.any());
    }
}
