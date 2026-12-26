//! Keep the default 3D scene affordable on high-density touch displays.
use super::{Engine, Scaling, Settings, WorldCamera};
use bevy::camera::RenderTarget;
use bevy::prelude::*;

#[cfg(target_arch = "wasm32")]
pub(super) fn high_dpi_touch() -> bool {
    web_sys::window()
        .and_then(|window| {
            window
                .match_media("(pointer: coarse) and (hover: none) and (min-resolution: 1.5dppx)")
                .ok()
                .flatten()
        })
        .is_some_and(|query| query.matches())
}

#[derive(Default)]
pub(super) struct Cadence {
    frames: u32,
    elapsed_ms: f32,
}

impl Cadence {
    fn sample(&mut self, scale: &mut f32, ms: f32) {
        // Ignore suspended tabs and bound the weight of a single compilation stall.
        if !(0.0 < ms && ms <= 200.0) {
            *self = Self::default();
            return;
        }
        self.frames += 1;
        self.elapsed_ms += ms.min(50.0);
        let native = *scale == 1.0;
        let sample_frames = if native { 60 } else { 240 };
        if self.frames < sample_frames {
            return;
        }
        let mean = self.elapsed_ms / self.frames as f32;
        if native && mean > 22.0 {
            *scale = 0.75;
        } else if !native && mean < 18.0 {
            *scale = 1.0;
        }
        *self = Self::default();
    }
}

pub(super) fn adapt(
    mut cadence: Local<Cadence>,
    mut scaling: ResMut<Scaling>,
    engine: NonSend<Engine>,
    time: Res<Time<Real>>,
    warmup: Option<Res<crate::streaming::Warmup>>,
    design: Option<Res<crate::ui_design::DesignSession>>,
    cameras: Query<(&Camera, &RenderTarget), (With<WorldCamera>, With<Camera3d>)>,
) {
    if scaling.settings != Settings::default() || !scaling.overrides.is_empty() {
        *cadence = Cadence::default();
        return;
    }
    let large = cameras.iter().any(|(camera, target)| {
        camera.is_active
            && camera.viewport.is_none()
            && matches!(target, RenderTarget::Window(_))
            && camera
                .physical_target_size()
                .is_some_and(|size| size.x.saturating_mul(size.y) >= 1600 * 900)
    });
    if engine.rebuild || !large || design.is_some_and(|session| session.active()) {
        scaling.controller.scale = 1.0;
        *cadence = Cadence::default();
    } else if engine.paused || !engine.running || warmup.is_some_and(|w| w.active()) {
        *cadence = Cadence::default();
    } else {
        // Browser frame intervals include render and presentation backpressure.
        cadence.sample(&mut scaling.controller.scale, time.delta_secs() * 1000.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::InsertEngine;
    use bevy::camera::RenderTargetInfo;
    use blockloom_core::quality::Setting;
    use std::time::Duration;

    #[test]
    fn cadence_ignores_stalls_and_requires_sustained_recovery() {
        let mut cadence = Cadence::default();
        let mut scale = 1.0;
        for ms in [175.0].into_iter().chain([16.7; 59]) {
            cadence.sample(&mut scale, ms);
        }
        assert_eq!(scale, 1.0);
        for ms in [33.3; 59].into_iter().chain([1500.0]).chain([33.3; 59]) {
            cadence.sample(&mut scale, ms);
        }
        assert_eq!(scale, 1.0);
        cadence.sample(&mut scale, 33.3);
        assert_eq!(scale, 0.75);
        for ms in [20.0; 240].into_iter().chain([16.7; 239]) {
            cadence.sample(&mut scale, ms);
        }
        assert_eq!(scale, 0.75);
        cadence.sample(&mut scale, 16.7);
        assert_eq!(scale, 1.0);
    }

    fn slow_game() -> (App, Entity) {
        let (_, receiver) = std::sync::mpsc::channel();
        let mut engine = Engine::new(receiver, blockloom_core::scene::Mode::ThreeD);
        engine.running = true;
        engine.rebuild = false;
        engine.paused = false;
        let mut app = App::new();
        let mut time = Time::<Real>::default();
        time.advance_by(Duration::from_millis(33));
        app.insert_engine(engine)
            .insert_resource(time)
            .init_resource::<Scaling>()
            .add_systems(PreUpdate, (super::super::feedback, adapt).chain());
        let mut camera = Camera::default();
        camera.computed.target_info = Some(RenderTargetInfo {
            physical_size: UVec2::new(960, 1701),
            scale_factor: 2.25,
        });
        let id = app
            .world_mut()
            .spawn((WorldCamera, camera, RenderTarget::default()))
            .id();
        (app, id)
    }

    fn run(app: &mut App) -> f32 {
        for _ in 0..60 {
            app.update();
        }
        app.world().resource::<Scaling>().controller.scale
    }

    #[test]
    fn adapts_only_large_full_window_3d_without_changing_the_project() {
        let (mut app, id) = slow_game();
        assert_eq!(run(&mut app), 1.0);
        app.world_mut().entity_mut(id).insert(Camera3d::default());
        assert_eq!(run(&mut app), 0.75);
        assert_eq!(
            app.world().non_send::<Engine>().project.settings.quality,
            Settings::default()
        );
        app.world_mut().get_mut::<Camera>(id).unwrap().viewport = Some(default());
        assert_eq!(run(&mut app), 1.0);
        app.world_mut().get_mut::<Camera>(id).unwrap().viewport = None;
        assert_eq!(run(&mut app), 0.75);
        app.world_mut()
            .get_mut::<Camera>(id)
            .unwrap()
            .computed
            .target_info = Some(RenderTargetInfo {
            physical_size: UVec2::new(1280, 720),
            scale_factor: 2.25,
        });
        assert_eq!(run(&mut app), 1.0);
    }

    #[test]
    fn pauses_warmup_and_overrides_stay_out_of_the_sample_window() {
        let (mut app, id) = slow_game();
        app.world_mut().entity_mut(id).insert(Camera3d::default());
        let mut warmup = crate::streaming::Warmup::default();
        warmup.open();
        app.insert_resource(warmup);
        assert_eq!(run(&mut app), 1.0);
        app.world_mut()
            .remove_resource::<crate::streaming::Warmup>();
        app.world_mut().non_send_mut::<Engine>().paused = true;
        assert_eq!(run(&mut app), 1.0);
        app.world_mut().non_send_mut::<Engine>().paused = false;
        app.world_mut()
            .non_send_mut::<Engine>()
            .project
            .settings
            .quality
            .resolution_scale = 0.875;
        assert_eq!(run(&mut app), 0.875);
        app.world_mut()
            .resource_mut::<Scaling>()
            .overrides
            .push((Setting::ResolutionScale, "1".into()));
        assert_eq!(run(&mut app), 1.0);
    }
}
