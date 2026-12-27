//! The real room behind the game: where the game would draw sky, a headset
//! that can shows the player what its cameras see. The eyes leave those
//! pixels see-through, and `native` or `web` puts the room under them.

use super::PlayerSpace;
use crate::engine::Engine;
use crate::vr_player::{OwnSeat, player_of};
use bevy::prelude::*;
use bevy_mod_xr::camera::XrCamera;

/// Whether the player's room can show behind the game, and whether it does.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Room {
    pub can: bool,
    /// The game wants it to.
    pub asked: bool,
    pub shown: bool,
}

/// Where this frame's [`Room::shown`] is settled.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Shown;

pub fn register(app: &mut App) {
    app.init_resource::<Room>()
        .add_systems(Last, (choose, clear).chain().in_set(Shown));
}

/// Shows it while the player's own settings ask for it.
fn choose(
    engine: NonSend<Engine>,
    own: Res<OwnSeat>,
    player: Option<ResMut<PlayerSpace>>,
    mut room: ResMut<Room>,
    mut told: Local<bool>,
) {
    let asked =
        engine.running && player_of(&engine, own.0).is_some_and(|(_, play)| play.player.real_room);
    if player.is_some() && asked && !room.can && !std::mem::replace(&mut *told, true) {
        info!("VR: this headset can't show the real room, so the game keeps its sky");
    }
    let shown = player.is_some() && asked && room.can;
    let can = room.can;
    room.set_if_neq(Room { can, asked, shown });
    if let Some(mut player) = player
        && player.room != shown
    {
        player.room = shown;
    }
}

/// Starts the eyes' pictures see-through instead of in the scene's colour.
fn clear(room: Res<Room>, mut eyes: Query<&mut Camera, With<XrCamera>>) {
    for mut eye in &mut eyes {
        let see_through = matches!(eye.clear_color, ClearColorConfig::Custom(_));
        if see_through != room.shown {
            eye.clear_color = if room.shown {
                ClearColorConfig::Custom(Color::NONE)
            } else {
                ClearColorConfig::Default
            };
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::xr::pictures::{SIZE, Stage};

    /// The room goes under what isn't covered, so a pixel nothing is drawn on
    /// has to stay see-through through every finishing pass, and a solid one
    /// solid.
    #[test]
    #[ignore = "needs a GPU or lavapipe"]
    fn the_room_shows_only_where_nothing_solid_is() {
        for msaa in [Msaa::Off, Msaa::Sample4] {
            let mut stage = Stage::new(msaa);
            stage.app.insert_resource(Room {
                shown: true,
                ..default()
            });
            stage.app.add_systems(Last, clear);
            for picture in stage.draw() {
                let pixel = |x: u32, y: u32| {
                    let at = ((y * SIZE + x) * 4) as usize;
                    [0, 1, 2, 3].map(|part| picture[at + part])
                };
                let sky = pixel(SIZE / 2, 4);
                assert_eq!(sky[3], 0, "the sky, {msaa:?}");
                // Dithering leaves a speck of colour, no more.
                assert!(sky[..3].iter().all(|&part| part <= 1), "{sky:?}, {msaa:?}");
                assert_eq!(pixel(SIZE / 2, SIZE - 4)[3], 255, "the floor, {msaa:?}");
            }
        }
    }
}
