//! The OpenXR side: the session, and the two eye cameras.

use super::{Buzz, Hand, PlayerSpace, between, level};
use crate::culling::Culling;
use crate::engine::PendingEffects;
use crate::post::PostStack;
use crate::verbs::calls;
use crate::world::WorldCamera;
use bevy::app::{AppExit, PluginGroupBuilder};
use bevy::camera::visibility::{VisibilitySystems, VisibleEntities};
use bevy::camera::{Exposure, Hdr, ManualTextureViewHandle};
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::light::ShadowFilteringMethod;
use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::transform::TransformSystems;
use bevy::window::PresentMode;
use bevy::winit::{UpdateMode, WinitSettings};
use bevy_mod_openxr::exts::OxrExtensions;
use bevy_mod_openxr::features::handtracking::HandTrackingPlugin;
use bevy_mod_openxr::init::OxrInitPlugin;
use bevy_mod_openxr::reference_space::OxrReferenceSpacePlugin;
use bevy_mod_openxr::render::{XR_TEXTURE_INDEX, update_views};
use bevy_mod_openxr::resources::OxrViews;
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_openxr::types::{AppInfo, Version};
use bevy_mod_xr::camera::XrCamera;
use bevy_mod_xr::session::{XrSessionCreated, XrState, XrStateChanged, XrTrackingRoot};
use bevy_mod_xr::spaces::XrSpaceLocationFlags;
use std::any::TypeId;
use std::path::PathBuf;

/// Bevy's plugins with OpenXR making the GPU device, since the headset's
/// runtime picks which GPU it can show.
pub fn add_plugins(app: &mut App, plugins: PluginGroupBuilder, title: &str) -> bool {
    let plugins = bevy_mod_openxr::add_xr_plugins(plugins)
        .set(OxrInitPlugin {
            app_info: AppInfo {
                name: title.to_owned().into(),
                version: Version(0, 0, 1),
            },
            exts: OxrExtensions::default(),
            ..default()
        })
        // Starts at the player's eyes, wherever they sit or stand.
        .set(OxrReferenceSpacePlugin {
            default_primary_ref_space: openxr::ReferenceSpaceType::LOCAL,
        })
        .disable::<HandTrackingPlugin>();
    app.add_plugins(plugins);
    *app.world().resource::<XrState>() != XrState::Unavailable
}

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
    // The headset sets the pace, so the window mustn't.
    let mut windows = app.world_mut().query::<&mut Window>();
    for mut window in windows.iter_mut(app.world_mut()) {
        window.present_mode = PresentMode::AutoNoVsync;
    }
    app.init_resource::<Rig>()
        // The headset paces the loop, whether or not the window has focus.
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::Continuous,
            unfocused_mode: UpdateMode::Continuous,
        })
        .add_systems(XrSessionCreated, find_floor)
        .add_systems(First, (take_off, show_on_window))
        .add_systems(Update, say_state)
        .add_systems(
            FixedUpdate,
            apply_verbs
                .after(crate::world::apply_common)
                .before(crate::world::clear_effects)
                .in_set(crate::world::SimulationSet),
        )
        .add_systems(
            PostUpdate,
            (
                (
                    see,
                    super::stand::step,
                    super::stand::wear,
                    put_on,
                    super::held::hold_in_hand,
                )
                    .chain()
                    .in_set(super::Stood)
                    .after(update_views)
                    .before(TransformSystems::Propagate),
                hide_far
                    .after(VisibilitySystems::CheckVisibility)
                    .before(VisibilitySystems::MarkNewlyHiddenEntitiesInvisible),
            ),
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
                    copy::<crate::sky::SkyView>,
                    copy::<crate::fog::FogView>,
                    copy::<crate::clouds::CloudView>,
                    copy::<crate::cloud_layers::LayerView>,
                    copy::<crate::water::UnderwaterView>,
                    copy::<bevy::pbr::ScreenSpaceTransmission>,
                    copy_depth_usage,
                ),
            ),
        );
    if let Some(dir) = std::env::var_os("BLOCKLOOM_XR_SHOT") {
        app.insert_resource(Shot {
            dir: dir.into(),
            frames: 0,
        })
        // Last, so the poses it prints are the ones drawn.
        .add_systems(Last, shoot);
    }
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

/// The floor of the player's room, as the headset has it set up.
#[derive(Component)]
struct Floor;

/// Follows the floor from the space the eyes are in, so sitting down and
/// standing up never start the session over.
fn find_floor(mut commands: Commands, session: Res<OxrSession>, old: Query<Entity, With<Floor>>) {
    for entity in &old {
        commands.entity(entity).despawn();
    }
    match session.create_reference_space(openxr::ReferenceSpaceType::STAGE, Isometry3d::IDENTITY) {
        Ok(space) => {
            commands.spawn((Floor, space.0));
        }
        Err(error) => {
            info!("VR: this headset doesn't say where the floor is, so it is guessed: {error}")
        }
    }
}

/// Notes where the player's head is, and their floor.
fn see(
    state: Res<XrState>,
    views: Res<OxrViews>,
    mut player: ResMut<PlayerSpace>,
    eyes: Query<(&XrCamera, &Transform)>,
    floors: Query<(&Transform, &XrSpaceLocationFlags), With<Floor>>,
) {
    if *state != XrState::Running || views.is_empty() {
        return;
    }
    let eye = |index| {
        eyes.iter()
            .find(|(eye, _)| eye.0 == index)
            .map(|(_, at)| at)
    };
    let (Some(left), Some(right)) = (eye(0), eye(1)) else {
        return;
    };
    player.head = between(left, right);
    if let Some((floor, _)) = floors.iter().find(|(_, seen)| seen.position_tracked) {
        player.floor = Some(floor.translation.y);
    }
}

/// Stands the player where the game put its camera, unless they stand as an
/// actor, and moves the camera to their head for everything that asks where
/// the player is looking from.
fn put_on(
    state: Res<XrState>,
    views: Res<OxrViews>,
    standing: Res<super::stand::Standing>,
    mut rig: ResMut<Rig>,
    mut player: ResMut<PlayerSpace>,
    mut cameras: Query<(Entity, &mut Transform), With<WorldCamera>>,
    mut roots: Query<&mut Transform, (With<XrTrackingRoot>, Without<WorldCamera>)>,
) {
    if *state != XrState::Running || views.is_empty() {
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
    player: Res<PlayerSpace>,
    mut rig: ResMut<Rig>,
    mut commands: Commands,
) {
    for (_, args) in calls(&effects, "vr_turn") {
        let degrees = args.first().and_then(|a| a.as_f64()).unwrap_or(0.0) as f32;
        rig.moved = turned(&rig.moved, &player.head, degrees.to_radians());
    }
    if calls(&effects, "vr_recenter").next().is_some() {
        rig.moved = recentered(&player.head);
    }
    for (_, args) in calls(&effects, "vr_rumble") {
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
    mut commands: Commands,
    world: Query<Option<Ref<C>>, With<WorldCamera>>,
    eyes: Query<(Entity, Has<C>), With<XrCamera>>,
) {
    let Ok(look) = world.single() else {
        return;
    };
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

/// Meshes past their last level of detail are as far from the eyes.
fn hide_far(culling: Res<Culling>, mut eyes: Query<&mut VisibleEntities, With<XrCamera>>) {
    let hidden = culling.lod_hidden();
    if hidden.is_empty() {
        return;
    }
    for mut visible in &mut eyes {
        visible
            .get_mut(TypeId::of::<Mesh3d>())
            .retain(|entity| !hidden.contains(entity));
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

/// `BLOCKLOOM_XR_SHOT=<folder>`: saves what each eye saw, then quits.
#[derive(Resource)]
struct Shot {
    dir: PathBuf,
    frames: u32,
}

const SHOT_AFTER: u32 = 240;
const SHOT_EXIT: u32 = 60;

fn shoot(
    mut commands: Commands,
    state: Res<XrState>,
    mut shot: ResMut<Shot>,
    placed: Query<(Entity, &GlobalTransform, Has<WorldCamera>), With<Camera3d>>,
    player: Res<PlayerSpace>,
    aimed: Res<crate::panels::Aimed>,
    pads: Query<&Gamepad, With<super::HandPad>>,
    mut exit: MessageWriter<AppExit>,
) {
    if *state != XrState::Running {
        return;
    }
    shot.frames += 1;
    if shot.frames == SHOT_AFTER {
        for (index, name) in [(0, "left"), (1, "right")] {
            commands
                .spawn(Screenshot::texture_view(ManualTextureViewHandle(
                    XR_TEXTURE_INDEX + index,
                )))
                .observe(save_to_disk(shot.dir.join(format!("{name}.png"))));
        }
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(shot.dir.join("window.png")));
        for (entity, at, world) in &placed {
            let (_, turn, at) = at.to_scale_rotation_translation();
            info!("VR shot: camera {entity} world={world} at {at} turned {turn}");
        }
        let eyes: Vec<Vec3> = placed
            .iter()
            .filter(|(.., world)| !world)
            .map(|(_, at, _)| at.translation())
            .collect();
        if let [left, right] = eyes[..] {
            let ipd = left.distance(right) * 1000.0;
            info!("VR shot: eyes {ipd:.1} mm apart");
        }
        info!("VR shot: {:?}", player.sense());
        info!(
            "VR shot: pointing at {:?}, gamepad {}",
            aimed.at,
            !pads.is_empty()
        );
    }
    if shot.frames == SHOT_AFTER + SHOT_EXIT {
        exit.write(AppExit::Success);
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
            .insert_resource(OxrViews(vec![openxr::View::default(); 2]))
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
