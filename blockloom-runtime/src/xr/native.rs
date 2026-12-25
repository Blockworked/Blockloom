//! The OpenXR side: the session, the player's floor, and pictures of what
//! they saw for a test.

use super::edges::Hidden;
use super::{Headset, PlayerSpace};
use crate::world::WorldCamera;
use bevy::app::{AppExit, PluginGroupBuilder};
use bevy::camera::ManualTextureViewHandle;
use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy_mod_openxr::exts::{OxrEnabledExtensions, OxrExtensions};
use bevy_mod_openxr::features::handtracking::HandTrackingPlugin;
use bevy_mod_openxr::init::OxrInitPlugin;
use bevy_mod_openxr::poll_events::{OxrEventHandlerExt, OxrEventIn};
use bevy_mod_openxr::reference_space::OxrReferenceSpacePlugin;
use bevy_mod_openxr::render::{XR_TEXTURE_INDEX, update_views};
use bevy_mod_openxr::resources::OxrFrameState;
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_openxr::types::{AppInfo, Version};
use bevy_mod_xr::camera::XrCamera;
use bevy_mod_xr::session::{XrSessionCreated, XrState};
use bevy_mod_xr::spaces::XrSpaceLocationFlags;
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
            exts: {
                let mut exts = OxrExtensions::default();
                exts.khr_visibility_mask = true;
                exts
            },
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

pub fn register(app: &mut App) {
    app.configure_sets(PostUpdate, super::Stood.after(update_views))
        .add_systems(XrSessionCreated, find_floor)
        .add_systems(PreUpdate, (note_pace, ask_what_is_hidden))
        .add_oxr_event_handler(forget_what_is_hidden)
        .add_systems(PostUpdate, note_floor.before(super::Stood));
    if super::controls::register(app) {
        super::hands::register(app);
    }
    if let Some(dir) = std::env::var_os("BLOCKLOOM_XR_SHOT") {
        app.insert_resource(Shot {
            dir: dir.into(),
            frames: 0,
        })
        // Last, so the poses it prints are the ones drawn.
        .add_systems(Last, shoot);
    }
}

/// The floor of the player's room, as the headset has it set up.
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
