//! The two eye cameras: they follow the player's head, which is the world
//! camera, and draw as it does. `native` runs them from OpenXR and `web` from a
//! browser.

use super::{Buzz, Hand, PlayerSpace, between, level};
use crate::engine::PendingEffects;
use crate::post::PostStack;
use crate::vr_player::{OwnSeat, calls_of};
use crate::world::WorldCamera;
use bevy::camera::{Exposure, Hdr};
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::light::ShadowFilteringMethod;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy::window::PresentMode;
use bevy::winit::{UpdateMode, WinitSettings};
use bevy_mod_xr::camera::XrCamera;
use bevy_mod_xr::session::{XrState, XrStateChanged, XrTrackingRoot};

/// The camera's own pose, put back before the game reads it again.
#[derive(Resource, Default)]
struct Rig {
    worn: Option<Worn>,
    /// Where turning and recentering have moved the player's space from the
    /// game's camera.
    moved: Transform,
}

struct Worn {
    camera: Entity,
    authored: Transform,
    shown: Transform,
}

pub fn register(app: &mut App) {
    super::room::register(app);
    // The headset sets the pace, so the window mustn't.
    let mut windows = app.world_mut().query::<&mut Window>();
    for mut window in windows.iter_mut(app.world_mut()) {
        window.present_mode = PresentMode::AutoNoVsync;
    }
    app.register_required_components::<XrCamera, super::EyeCamera>();
    app.init_resource::<Rig>()
        // The headset paces the loop, whether or not the window has focus.
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::Continuous,
            unfocused_mode: UpdateMode::Continuous,
        })
        .add_systems(First, (take_off, show_on_window))
        .add_systems(Update, say_state)
        .add_systems(
            FixedUpdate,
            apply_verbs
                .after(crate::world::apply_common)
                .before(crate::world::clear_effects)
                .run_if(resource_exists::<PlayerSpace>)
                .in_set(crate::world::SimulationSet),
        )
        .add_systems(
            PostUpdate,
            (
                see,
                super::stand::step,
                super::stand::wear,
                put_on,
                super::held::hold_in_hand,
            )
                .chain()
                .run_if(resource_exists::<PlayerSpace>)
                .in_set(super::Stood)
                .before(TransformSystems::Propagate),
        )
        .add_systems(
            Last,
            (
                (
                    copy::<Exposure>,
                    copy::<Tonemapping>,
                    copy::<DebandDither>,
                    copy::<Hdr>,
                    copy::<Msaa>,
                    copy::<PostStack>,
                    copy::<
                        bevy::anti_alias::contrast_adaptive_sharpening::ContrastAdaptiveSharpening,
                    >,
                    copy::<ShadowFilteringMethod>,
                    copy::<EnvironmentMapLight>,
                ),
                (
                    copy::<DepthPrepass>,
                    copy::<crate::passes::WorkingTargets>,
                    copy_outdoors::<crate::sky::SkyView>,
                    copy_outdoors::<crate::fog::FogView>,
                    copy_outdoors::<crate::clouds::CloudView>,
                    copy_outdoors::<crate::cloud_layers::LayerView>,
                    copy::<crate::water::UnderwaterView>,
                    copy::<bevy::pbr::ScreenSpaceTransmission>,
                    copy_depth_usage,
                ),
            )
                .after(super::room::Shown),
        );
}

/// Gives the game its own camera pose back.
fn take_off(mut rig: ResMut<Rig>, mut cameras: Query<&mut Transform, With<WorldCamera>>) {
    let Some(worn) = rig.worn.take() else {
        return;
    };
    // Anything that has moved it since means it.
    if let Ok(mut camera) = cameras.get_mut(worn.camera)
        && *camera == worn.shown
    {
        *camera = worn.authored;
    }
}

/// Notes where the player's head is.
fn see(state: Res<XrState>, mut player: ResMut<PlayerSpace>, eyes: Query<(&XrCamera, &Transform)>) {
    if *state != XrState::Running {
        return;
    }
    let eye = |index| {
        eyes.iter()
            .find(|(eye, _)| eye.0 == index)
            .map(|(_, at)| at)
    };
    if let (Some(left), Some(right)) = (eye(0), eye(1)) {
        player.head = between(left, right);
    }
}

/// Stands the player where the game put its camera, unless they stand as an
/// actor, and moves the camera to their head for everything that asks where
/// the player is looking from.
fn put_on(
    state: Res<XrState>,
    eyes: Query<(), With<XrCamera>>,
    standing: Res<super::stand::Standing>,
    mut rig: ResMut<Rig>,
    mut player: ResMut<PlayerSpace>,
    mut cameras: Query<(Entity, &mut Transform), With<WorldCamera>>,
    mut roots: Query<&mut Transform, (With<XrTrackingRoot>, Without<WorldCamera>)>,
) {
    if *state != XrState::Running || eyes.is_empty() {
        return;
    }
    let (Ok((entity, mut camera)), Ok(mut root)) = (cameras.single_mut(), roots.single_mut())
    else {
        return;
    };
    if standing.actor.is_some() {
        // Their head is the game's camera, so there is nothing to give back.
        root.set_if_neq(player.root);
        camera.set_if_neq(player.root * player.head);
        return;
    }
    let authored = *camera;
    root.set_if_neq(level(&authored) * rig.moved);
    let shown = *root * player.head;
    camera.set_if_neq(shown);
    player.root = *root;
    rig.worn = Some(Worn {
        camera: entity,
        authored,
        shown,
    });
}

/// The player's space turned `by` radians about the head, which stays put.
fn turned(moved: &Transform, head: &Transform, by: f32) -> Transform {
    let mut moved = *moved;
    let pivot = moved * head.translation;
    moved.rotate_around(pivot, Quat::from_rotation_y(by));
    moved
}

/// Where the player's space goes so the head is at the game's camera,
/// facing its way.
fn recentered(head: &Transform) -> Transform {
    let level = level(head);
    let back = level.rotation.inverse();
    Transform::from_translation(back * -level.translation).with_rotation(back)
}

fn apply_verbs(
    effects: Res<PendingEffects>,
    own: Res<OwnSeat>,
    player: Res<PlayerSpace>,
    mut rig: ResMut<Rig>,
    mut commands: Commands,
) {
    for args in calls_of(&effects, "vr_turn", own.0) {
        let degrees = args.first().and_then(|a| a.as_f64()).unwrap_or(0.0) as f32;
        rig.moved = turned(&rig.moved, &player.head, degrees.to_radians());
    }
    if calls_of(&effects, "vr_recenter", own.0).next().is_some() {
        rig.moved = recentered(&player.head);
    }
    for args in calls_of(&effects, "vr_rumble", own.0) {
        let number = |i: usize| args.get(i).and_then(|a| a.as_f64()).unwrap_or(0.0) as f32;
        let left = args.first().and_then(|a| a.as_str()) == Some("left hand");
        commands.trigger(Buzz {
            hand: Some(if left { Hand::Left } else { Hand::Right }),
            strength: number(1) / 100.0,
            seconds: number(2),
        });
    }
}

/// The left eye's picture is the window's too, while the headset draws.
fn show_on_window(
    mut commands: Commands,
    state: Res<XrState>,
    eyes: Query<(Entity, &XrCamera, Has<super::mirror::Mirrored>)>,
) {
    let running = *state == XrState::Running;
    for (entity, eye, shown) in &eyes {
        let show = running && eye.0 == 0;
        if show && !shown {
            commands.entity(entity).insert(super::mirror::Mirrored);
        } else if !show && shown {
            commands.entity(entity).remove::<super::mirror::Mirrored>();
        }
    }
}

/// Keeps one of the world camera's looks on both eyes.
fn copy<C: Component + Clone>(
    commands: Commands,
    world: Query<Option<Ref<C>>, With<WorldCamera>>,
    eyes: Query<(Entity, Has<C>), With<XrCamera>>,
) {
    if let Ok(look) = world.single() {
        look_alike(commands, look, eyes);
    }
}

/// The same for what is drawn behind the scene and all through its air, which
/// gives way to the player's own room.
fn copy_outdoors<C: Component + Clone>(
    commands: Commands,
    room: Res<super::room::Room>,
    world: Query<Option<Ref<C>>, With<WorldCamera>>,
    eyes: Query<(Entity, Has<C>), With<XrCamera>>,
) {
    if let Ok(look) = world.single() {
        look_alike(commands, look.filter(|_| !room.shown), eyes);
    }
}

fn look_alike<C: Component + Clone>(
    mut commands: Commands,
    look: Option<Ref<C>>,
    eyes: Query<(Entity, Has<C>), With<XrCamera>>,
) {
    for (eye, has) in &eyes {
        match &look {
            Some(look) if !has || look.is_changed() => {
                commands.entity(eye).try_insert(C::clone(look));
            }
            None if has => {
                commands.entity(eye).try_remove::<C>();
            }
            _ => {}
        }
    }
}

/// Water and fog read the camera's own depth.
fn copy_depth_usage(
    world: Query<&Camera3d, (With<WorldCamera>, Without<XrCamera>)>,
    mut eyes: Query<&mut Camera3d, With<XrCamera>>,
) {
    let Ok(world) = world.single() else {
        return;
    };
    for mut eye in &mut eyes {
        if eye.depth_texture_usages.0 != world.depth_texture_usages.0 {
            eye.depth_texture_usages = world.depth_texture_usages;
        }
    }
}

fn say_state(mut changes: MessageReader<XrStateChanged>, mut said: Local<Option<XrState>>) {
    for change in changes.read() {
        // Being seen and having focus each say it is running again.
        if said.replace(change.0) == Some(change.0) {
            continue;
        }
        match change.0 {
            XrState::Running => info!("VR: the headset is showing the game"),
            XrState::Stopping => info!("VR: the headset stopped showing the game"),
            XrState::Exiting { .. } => info!("VR: the headset's session ended"),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game camera that eases towards a spot from wherever it is, as the
    /// follow cameras do.
    fn ease(mut cameras: Query<&mut Transform, With<WorldCamera>>) {
        let mut camera = cameras.single_mut().unwrap();
        let goal = Transform::from_xyz(4.0, 3.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y);
        camera.translation = camera.translation.lerp(goal.translation, 0.2);
        camera.rotation = camera.rotation.slerp(goal.rotation, 0.2);
    }

    #[derive(Resource, Default)]
    struct Seen(Vec<Transform>);

    fn note(cameras: Query<&Transform, With<WorldCamera>>, mut seen: ResMut<Seen>) {
        seen.0.push(*cameras.single().unwrap());
    }

    fn world(state: XrState) -> App {
        let mut app = App::new();
        app.init_resource::<Rig>()
            .init_resource::<PlayerSpace>()
            .init_resource::<super::super::stand::Standing>()
            .init_resource::<Seen>()
            .insert_resource(state)
            .add_systems(First, (take_off, show_on_window))
            .add_systems(Update, (ease, note).chain())
            .add_systems(PostUpdate, (see, put_on).chain());
        app.world_mut().spawn((WorldCamera, Transform::default()));
        let root = app.world_mut().spawn(XrTrackingRoot).id();
        for (index, x) in [(0, -0.03), (1, 0.03)] {
            app.world_mut().spawn((
                XrCamera(index),
                Transform::from_xyz(x + 0.2, 0.1, 0.0).with_rotation(Quat::from_rotation_y(0.5)),
                ChildOf(root),
            ));
        }
        app
    }

    #[test]
    fn the_games_camera_never_feels_the_head() {
        let run = |state| {
            let mut app = world(state);
            for _ in 0..50 {
                app.update();
            }
            std::mem::take(&mut app.world_mut().resource_mut::<Seen>().0)
        };
        assert_eq!(run(XrState::Running), run(XrState::Idle));
    }

    #[test]
    fn the_camera_is_drawn_from_the_head() {
        let mut app = world(XrState::Running);
        for _ in 0..100 {
            app.update();
        }
        let mut cameras = app
            .world_mut()
            .query_filtered::<&Transform, With<WorldCamera>>();
        let shown = *cameras.single(app.world()).unwrap();
        let authored = *app.world().resource::<Seen>().0.last().unwrap();
        let head = Transform::from_xyz(0.2, 0.1, 0.0).with_rotation(Quat::from_rotation_y(0.5));
        let wanted = level(&authored) * head;
        assert!(shown.translation.abs_diff_eq(wanted.translation, 1e-4));
        assert!(shown.rotation.abs_diff_eq(wanted.rotation, 1e-4));
    }

    #[test]
    fn the_eyes_stay_as_far_apart_as_the_headset_says() {
        let mut app = world(XrState::Running);
        app.add_plugins(TransformPlugin);
        // A game that scales its camera doesn't stretch the player.
        app.world_mut()
            .query_filtered::<&mut Transform, With<WorldCamera>>()
            .single_mut(app.world_mut())
            .unwrap()
            .scale = Vec3::splat(3.0);
        for _ in 0..3 {
            app.update();
        }
        let mut eyes = app
            .world_mut()
            .query_filtered::<&GlobalTransform, With<XrCamera>>();
        let at: Vec<Vec3> = eyes.iter(app.world()).map(|at| at.translation()).collect();
        assert!((at[0].distance(at[1]) - 0.06).abs() < 1e-5, "{at:?}");
    }

    #[test]
    fn turning_keeps_the_head_where_it_is() {
        let head = Transform::from_xyz(0.4, 0.1, -0.2).with_rotation(Quat::from_rotation_y(0.3));
        let mut moved = Transform::IDENTITY;
        for _ in 0..3 {
            moved = turned(&moved, &head, 0.5);
        }
        let now = moved * head;
        assert!(now.translation.abs_diff_eq(head.translation, 1e-5));
        assert!(now.rotation.abs_diff_eq(Quat::from_rotation_y(1.8), 1e-5));
    }

    #[test]
    fn recentering_puts_a_wandered_head_at_the_camera() {
        let head = Transform::from_xyz(1.4, 0.3, -2.0).with_rotation(Quat::from_euler(
            EulerRot::YXZ,
            2.0,
            -0.4,
            0.1,
        ));
        let now = recentered(&head) * head;
        assert!(now.translation.abs_diff_eq(Vec3::ZERO, 1e-5));
        // Level still: only the way it faces is put right.
        assert!(level(&now).forward().abs_diff_eq(Vec3::NEG_Z, 1e-5));
        assert!(
            (recentered(&head) * Transform::IDENTITY)
                .up()
                .abs_diff_eq(Vec3::Y, 1e-5)
        );
    }

    #[test]
    fn a_rebuilt_camera_keeps_its_own_pose() {
        let mut app = world(XrState::Running);
        app.update();
        let old = app
            .world_mut()
            .query_filtered::<Entity, With<WorldCamera>>()
            .single(app.world())
            .unwrap();
        app.world_mut().despawn(old);
        app.world_mut()
            .spawn((WorldCamera, Transform::from_xyz(9.0, 0.0, 0.0)));
        app.world_mut().run_schedule(First);
        let mut cameras = app
            .world_mut()
            .query_filtered::<&Transform, With<WorldCamera>>();
        assert_eq!(
            cameras.single(app.world()).unwrap().translation,
            Vec3::new(9.0, 0.0, 0.0)
        );
    }

    #[test]
    fn the_eyes_take_on_and_drop_the_cameras_looks() {
        let mut app = App::new();
        app.add_systems(Last, copy::<Msaa>);
        let camera = app.world_mut().spawn((WorldCamera, Msaa::Sample4)).id();
        let eye = app.world_mut().spawn(XrCamera(0)).id();
        let look = |app: &App| app.world().get::<Msaa>(eye).copied();
        app.update();
        assert_eq!(look(&app), Some(Msaa::Sample4));
        app.world_mut().entity_mut(camera).insert(Msaa::Off);
        app.update();
        assert_eq!(look(&app), Some(Msaa::Off));
        app.world_mut().entity_mut(camera).remove::<Msaa>();
        app.update();
        assert_eq!(look(&app), None);
    }
}
