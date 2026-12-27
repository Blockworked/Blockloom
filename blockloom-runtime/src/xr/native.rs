//! The OpenXR side: the session, the player's floor, and pictures of what
//! they saw for a test.

use super::bare::{Bare, JOINTS, Joint, Seen};
use super::edges::Hidden;
use super::room::{Room, Shown};
use super::{Headset, PlayerSpace};
use crate::module::{AddModule, BlockloomModule};
use crate::world::WorldCamera;
use bevy::app::{AppExit, PluginGroupBuilder};
use bevy::camera::ManualTextureViewHandle;
use bevy::prelude::*;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy_mod_openxr::environment_blend_mode::OxrEnvironmentBlendModes;
use bevy_mod_openxr::exts::{OxrEnabledExtensions, OxrExtensions};
use bevy_mod_openxr::features::fb_passthrough::{create_passthrough, supports_passthrough};
use bevy_mod_openxr::features::handtracking::HandTrackingPlugin;
use bevy_mod_openxr::init::OxrInitPlugin;
use bevy_mod_openxr::layer_builder::{CompositionLayer, LayerProvider, PassthroughLayer};
use bevy_mod_openxr::poll_events::{OxrEventHandlerExt, OxrEventIn};
use bevy_mod_openxr::reference_space::OxrReferenceSpacePlugin;
use bevy_mod_openxr::render::{XR_TEXTURE_INDEX, update_views};
use bevy_mod_openxr::resources::{
    OxrFrameState, OxrInstance, OxrPassthrough, OxrPassthroughLayerFB, OxrRenderLayers,
    OxrSystemId, Pipelined,
};
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_openxr::types::{AppInfo, Version};
use bevy_mod_xr::camera::XrCamera;
use bevy_mod_xr::session::{XrSessionCreated, XrState};
use bevy_mod_xr::spaces::{XrPrimaryReferenceSpace, XrSpaceLocationFlags};
use std::path::PathBuf;

/// Bevy's plugins with OpenXR making the GPU device, since the headset's
/// runtime picks which GPU it can show.
pub fn add_plugins(app: &mut App, plugins: PluginGroupBuilder, title: &str) -> bool {
    // Keep OpenXR frame ownership on one loop on standalone Vulkan devices.
    #[cfg(target_os = "android")]
    let plugins = plugins.disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>();
    let plugins = bevy_mod_openxr::add_xr_plugins(plugins)
        .set(OxrInitPlugin {
            app_info: AppInfo {
                name: title.to_owned().into(),
                version: Version(0, 0, 1),
            },
            exts: {
                let world = app.world();
                let mut exts = crate::api::engine_extensions(world)
                    | OxrExtensions::from(super::display::DisplayPlugin.openxr_extensions(world))
                    | OxrExtensions::from(super::meta::MetaXr.openxr_extensions(world));
                exts.khr_visibility_mask = true;
                exts.enable_hand_tracking();
                exts
            },
            ..default()
        })
        // Starts at the player's eyes, wherever they sit or stand.
        .set(OxrReferenceSpacePlugin {
            default_primary_ref_space: openxr::ReferenceSpaceType::LOCAL,
        })
        .disable::<HandTrackingPlugin>();
    #[cfg(target_os = "android")]
    let plugins = plugins.set(bevy_mod_xr::session::XrSessionPlugin { auto_handle: false });
    app.add_plugins(plugins);
    #[cfg(target_os = "android")]
    standalone_sessions(app);
    *app.world().resource::<XrState>() != XrState::Unavailable
}

#[cfg(any(target_os = "android", test))]
fn standalone_sessions(app: &mut App) {
    use bevy_mod_openxr::init::should_run_frame_loop;
    use bevy_mod_xr::session::{XrFirst, XrHandleEvents, auto_handle_session};
    // Android can suspend the activity immediately after STOPPING. Handle it
    // between polling and xrEndSession, before the event loop goes to sleep.
    app.add_systems(
        XrFirst,
        auto_handle_session.in_set(XrHandleEvents::ExitEvents),
    )
    .add_systems(
        XrFirst,
        park_eyes
            .after(XrHandleEvents::FrameLoop)
            .run_if(not(should_run_frame_loop)),
    );
}

// No image was acquired this tick. Never draw into the last released image.
#[cfg(any(target_os = "android", test))]
fn park_eyes(mut eyes: Query<&mut Camera, With<XrCamera>>) {
    for mut eye in &mut eyes {
        if eye.is_active {
            eye.is_active = false;
        }
    }
}

#[test]
fn standalone_ends_the_session_in_the_last_frame_before_suspend() {
    use bevy_mod_openxr::resources::OxrSessionStarted;
    use bevy_mod_xr::session::{
        XrEndSessionMessage, XrFirst, XrHandleEvents, XrSessionPlugin, XrStateChanged,
    };
    let mut app = App::new();
    app.add_plugins(XrSessionPlugin { auto_handle: false });
    standalone_sessions(&mut app);
    let eye = app.world_mut().spawn(XrCamera(0)).id();
    let other = app.world_mut().spawn(Camera::default()).id();
    app.insert_resource(OxrSessionStarted(true))
        .insert_resource(XrState::Running);
    app.world_mut().run_schedule(XrFirst);
    assert!(app.world().get::<Camera>(eye).unwrap().is_active);
    app.insert_resource(XrState::Stopping);
    app.add_systems(
        XrFirst,
        (|state: Res<XrState>, mut events: MessageWriter<XrStateChanged>| {
            events.write(XrStateChanged(*state));
        })
        .in_set(XrHandleEvents::Poll),
    )
    .add_systems(
        XrFirst,
        (|state: Res<XrState>, mut stops: MessageReader<XrEndSessionMessage>| {
            assert_eq!(
                stops.read().count(),
                usize::from(*state == XrState::Stopping)
            );
        })
        .in_set(XrHandleEvents::SessionStateUpdateEvents),
    );
    app.world_mut().run_schedule(XrFirst);
    assert!(!app.world().get::<Camera>(eye).unwrap().is_active);
    assert!(app.world().get::<Camera>(other).unwrap().is_active);
    app.insert_resource(OxrSessionStarted(false))
        .insert_resource(XrState::Idle);
    let fresh = app.world_mut().spawn(XrCamera(1)).id();
    app.world_mut().run_schedule(XrFirst);
    assert!(!app.world().get::<Camera>(fresh).unwrap().is_active);
}

// The Quest 3 driver can hang with many indirect submissions outstanding.
// Select CPU mesh preparation before plugin finish and again on device recovery.
#[cfg(any(target_os = "android", test))]
pub(super) fn standalone_rendering(app: &mut App) {
    use bevy::light::cluster::ClusterConfig;
    use bevy::render::batching::gpu_preprocessing::{
        GpuPreprocessingMode, GpuPreprocessingSupport,
    };
    use bevy::render::{RenderStartup, init_gpu_resource};
    // Both CPU grids are rebuilt for each eye, even in a room with no local lights.
    app.init_resource::<crate::culling::OcclusionPolicy>();
    let mut occlusion = app
        .world_mut()
        .resource_mut::<crate::culling::OcclusionPolicy>();
    occlusion.width = occlusion.width.min(96);
    app.register_required_components_with::<super::EyeCamera, ClusterConfig>(|| {
        ClusterConfig::FixedZ {
            total: 256,
            z_slices: 8,
            z_config: default(),
            dynamic_resizing: true,
        }
    });
    let cpu = GpuPreprocessingSupport {
        max_supported_mode: GpuPreprocessingMode::None,
    };
    app.sub_app_mut(RenderApp).insert_resource(cpu).add_systems(
        RenderStartup,
        (move |mut support: ResMut<GpuPreprocessingSupport>| *support = cpu)
            .after(init_gpu_resource::<GpuPreprocessingSupport>),
    );
}

pub fn register(app: &mut App) {
    #[cfg(target_os = "android")]
    standalone_rendering(app);
    app.add_module(super::display::DisplayPlugin)
        .add_module(super::meta::MetaXr)
        .configure_sets(PostUpdate, super::Stood.after(update_views))
        .add_systems(XrSessionCreated, find_floor)
        .add_systems(
            PreUpdate,
            (
                note_pace.before(crate::quality::feedback),
                ask_what_is_hidden,
            ),
        )
        .add_oxr_event_handler(forget_what_is_hidden)
        .add_systems(PostUpdate, note_floor.before(super::Stood));
    if super::controls::register(app) {
        super::hands::register(app);
        app.add_systems(XrSessionCreated, follow_hands).add_systems(
            PreUpdate,
            see_hands
                .in_set(super::hands::Felt)
                .run_if(resource_exists::<Trackers>),
        );
    }
    see_room(app);
    if let Some(dir) = std::env::var_os("BLOCKLOOM_XR_SHOT") {
        app.insert_resource(Shot {
            dir: dir.into(),
            frames: 0,
        })
        // Last, so the poses it prints are the ones drawn.
        .add_systems(Last, shoot);
    }
}

/// Asks each eye's lens what of its picture it can't show.
fn ask_what_is_hidden(
    mut commands: Commands,
    session: Option<Res<OxrSession>>,
    extensions: Option<Res<OxrEnabledExtensions>>,
    eyes: Query<(Entity, &XrCamera), Without<Hidden>>,
) {
    let (Some(session), Some(extensions)) = (session, extensions) else {
        return;
    };
    for (entity, eye) in &eyes {
        let mask = extensions.khr_visibility_mask.then(|| {
            session.get_visibility_mask_khr(
                openxr::ViewConfigurationType::PRIMARY_STEREO,
                eye.0,
                openxr::VisibilityMaskTypeKHR::HIDDEN_TRIANGLE_MESH,
            )
        });
        let corners = match mask {
            Some(Ok(mask)) => mask
                .indices
                .iter()
                .filter_map(|&index| mask.vertices.get(index as usize))
                .map(|corner| Vec2::new(corner.x, corner.y))
                .collect(),
            Some(Err(error)) => {
                info!("VR: this headset didn't say what its lenses hide: {error}");
                default()
            }
            None => default(),
        };
        commands.entity(entity).insert(Hidden(corners));
    }
}

/// Moving the lenses apart or closer changes it.
fn forget_what_is_hidden(
    event: OxrEventIn,
    mut commands: Commands,
    eyes: Query<Entity, With<Hidden>>,
) {
    if let openxr::Event::VisibilityMaskChangedKHR(_) = *event {
        for eye in &eyes {
            commands.entity(eye).remove::<Hidden>();
        }
    }
}

fn note_pace(frame: Option<Res<OxrFrameState>>, mut headset: ResMut<Headset>) {
    let Some(frame) = frame else {
        return;
    };
    let ms = frame.predicted_display_period.as_nanos() as f32 / 1e6;
    if ms > 0.0 && headset.frame_ms.is_none_or(|was| (was - ms).abs() > 0.1) {
        headset.frame_ms = Some(ms);
    }
}

/// Follows each bare hand's joints, left then right.
#[derive(Resource)]
struct Trackers([openxr::HandTracker; 2]);

fn follow_hands(
    mut commands: Commands,
    session: Res<OxrSession>,
    instance: Res<OxrInstance>,
    system: Res<OxrSystemId>,
    extensions: Option<Res<OxrEnabledExtensions>>,
) {
    commands.remove_resource::<Trackers>();
    if !extensions.is_some_and(|on| on.ext_hand_tracking)
        || !instance.supports_hand_tracking(system.0).unwrap_or(false)
    {
        return;
    }
    let track = |hand| session.create_hand_tracker(hand);
    let trackers = track(openxr::HandEXT::LEFT)
        .and_then(|left| Ok(Trackers([left, track(openxr::HandEXT::RIGHT)?])));
    match trackers {
        Ok(trackers) => commands.insert_resource(trackers),
        // Most headsets on a PC have only controllers.
        Err(error) => debug!("VR: this headset doesn't see bare hands: {error}"),
    }
}

/// Reads the joints for when the picture being made is shown.
fn see_hands(
    trackers: Res<Trackers>,
    session: Res<OxrSession>,
    base: Res<XrPrimaryReferenceSpace>,
    frame: Res<OxrFrameState>,
    pipelined: Option<Res<Pipelined>>,
    mut bare: ResMut<Bare>,
) {
    let ahead = pipelined.map_or(0, |_| frame.predicted_display_period.as_nanos());
    let when = openxr::Time::from_nanos(frame.predicted_display_time.as_nanos() + ahead);
    let known = openxr::SpaceLocationFlags::POSITION_VALID;
    bare.0 = trackers.0.each_ref().map(|tracker| {
        let (joints, aim) = super::meta::hand(&session, tracker, &base, when)?;
        let mut seen = [Joint::default(); JOINTS];
        for (seen, joint) in seen.iter_mut().zip(&joints) {
            if !joint.location_flags.contains(known) {
                return None;
            }
            let at = joint.pose.position;
            *seen = Joint {
                at: Vec3::new(at.x, at.y, at.z),
                radius: joint.radius,
            };
        }
        Some(Seen { joints: seen, aim })
    });
}

/// Puts the player's room under the game while it shows: as a layer of its
/// own on Meta's headsets, and by blending on others.
fn see_room(app: &mut App) {
    let world = app.world();
    let layered = world
        .get_resource::<OxrEnabledExtensions>()
        .is_some_and(|on| on.fb_passthrough)
        && world
            .get_resource::<OxrInstance>()
            .zip(world.get_resource::<OxrSystemId>())
            .is_some_and(|(instance, system)| {
                supports_passthrough(instance, *system).unwrap_or(false)
            });
    let blends = world
        .get_resource::<OxrEnvironmentBlendModes>()
        .is_some_and(|modes| {
            let modes = modes.available_blend_modes();
            modes.contains(&openxr::EnvironmentBlendMode::ALPHA_BLEND)
        });
    if layered {
        app.add_plugins(ExtractResourcePlugin::<RoomShown>::default())
            .init_resource::<RoomShown>()
            .add_systems(
                Last,
                (|room: Res<Room>, mut shown: ResMut<RoomShown>| {
                    shown.set_if_neq(RoomShown(room.shown));
                })
                .after(Shown),
            )
            .sub_app_mut(RenderApp)
            .add_systems(
                Render,
                (
                    look_through.run_if(resource_added::<OxrSession>),
                    pause_room.run_if(resource_exists_and_changed::<RoomShown>),
                )
                    .chain()
                    .in_set(RenderSystems::PrepareAssets),
            );
    } else if blends {
        app.add_systems(Last, blend_room.after(Shown));
    }
    app.insert_resource(Room {
        can: layered || blends,
        ..default()
    });
}

/// Tells the headset to blend the game over the room, or not.
fn blend_room(room: Res<Room>, mut modes: ResMut<OxrEnvironmentBlendModes>) {
    if room.is_changed() {
        modes.set_blend_mode(if room.shown {
            openxr::EnvironmentBlendMode::ALPHA_BLEND
        } else {
            openxr::EnvironmentBlendMode::OPAQUE
        });
    }
}

/// [`Room::shown`] where the layers are.
#[derive(Resource, Clone, Copy, Default, PartialEq, ExtractResource)]
#[extract_app(RenderApp)]
struct RoomShown(bool);

/// The room, under everything while it shows.
struct RoomLayer;

impl LayerProvider for RoomLayer {
    fn get<'a>(&'a self, world: &'a World) -> Option<Box<dyn CompositionLayer<'a> + 'a>> {
        let shown = world.get_resource::<RoomShown>().is_some_and(|room| room.0);
        shown.then(|| PassthroughLayer.get(world)).flatten()
    }
}

/// Asks a new session for the room, paused until the game wants it, since the
/// cameras cost the headset some power.
fn look_through(world: &mut World) {
    let made = create_passthrough(
        world.resource::<OxrSession>(),
        openxr::PassthroughFlagsFB::EMPTY,
        openxr::PassthroughLayerPurposeFB::RECONSTRUCTION,
    );
    match made {
        Ok((room, layer)) => {
            world.insert_resource(room);
            world.insert_resource(layer);
            if let Some(mut shown) = world.get_resource_mut::<RoomShown>() {
                shown.set_changed();
            }
            let mut layers = world.resource_mut::<OxrRenderLayers>();
            if layers.len() < 2 {
                layers.insert(0, Box::new(RoomLayer));
            }
        }
        Err(error) => warn!("VR: the headset didn't give the game the real room: {error}"),
    }
}

fn pause_room(
    shown: Res<RoomShown>,
    room: Option<Res<OxrPassthrough>>,
    layer: Option<Res<OxrPassthroughLayerFB>>,
) {
    let (Some(room), Some(layer)) = (room, layer) else {
        return;
    };
    let done = if shown.0 {
        room.start().and_then(|_| layer.resume())
    } else {
        layer.pause().and_then(|_| room.pause())
    };
    if let Err(error) = done {
        debug!("VR: the real room didn't start or pause: {error}");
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

fn note_floor(
    mut player: ResMut<PlayerSpace>,
    floors: Query<(&Transform, &XrSpaceLocationFlags), With<Floor>>,
) {
    if let Some((floor, _)) = floors.iter().find(|(_, seen)| seen.position_tracked) {
        player.floor = Some(floor.translation.y);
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
