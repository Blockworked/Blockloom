//! The OpenXR side: the session, the player's floor, and pictures of what
//! they saw for a test.

use super::PlayerSpace;
use crate::world::WorldCamera;
use bevy::app::{AppExit, PluginGroupBuilder};
use bevy::camera::ManualTextureViewHandle;
use bevy::prelude::*;
use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
use bevy_mod_openxr::exts::OxrExtensions;
use bevy_mod_openxr::features::handtracking::HandTrackingPlugin;
use bevy_mod_openxr::init::OxrInitPlugin;
use bevy_mod_openxr::reference_space::OxrReferenceSpacePlugin;
use bevy_mod_openxr::render::{XR_TEXTURE_INDEX, update_views};
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_openxr::types::{AppInfo, Version};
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

pub fn register(app: &mut App) {
    app.configure_sets(PostUpdate, super::Stood.after(update_views))
        .add_systems(XrSessionCreated, find_floor)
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
