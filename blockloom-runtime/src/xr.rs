//! A 3D game on a VR headset.
//!
//! The world camera stays the one camera the game knows. With a headset on it
//! is the player's head, and two eye cameras follow it and copy how it draws.
//! Without one the game runs flat.

use bevy::app::PluginGroupBuilder;
use bevy::prelude::*;
use blockloom_core::scene::Mode;
use blockloom_core::sense::{VrPoseSense, VrSense};

#[cfg(headset)]
mod bare;
#[cfg(openxr)]
mod controls;
#[cfg(openxr)]
mod display;
#[cfg(headset)]
mod edges;
#[cfg(headset)]
mod eyes;
#[cfg(all(headset, any(target_arch = "wasm32", test)))]
mod frame;
#[cfg(headset)]
mod hands;
#[cfg(headset)]
mod keyboard;
#[cfg(openxr)]
mod meta;
#[cfg(openxr)]
mod native;
#[cfg(headset)]
mod room;
#[cfg(all(headset, target_arch = "wasm32"))]
mod web;

pub mod held;
mod mirror;
#[cfg(headset)]
mod pair;
#[cfg(all(test, openxr))]
pub(crate) mod pictures;
#[cfg(headset)]
mod sun;
pub use mirror::Mirrored;
pub mod stand;
mod veil;

/// Present while this world draws to a headset as well as its window. In a
/// browser that comes and goes with the player's session.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct Headset {
    /// How long it shows each picture for, once it says.
    pub frame_ms: Option<f32>,
    pub performance: blockloom_core::quality::VrPerformance,
}

/// Count renderable game frames in real time, independently of display Hz.
#[cfg(headset)]
#[derive(Default, Resource)]
struct FrameMeter {
    elapsed: f32,
    frames: u32,
    samples: u32,
}

#[cfg(headset)]
impl FrameMeter {
    fn tick(&mut self, seconds: f32) -> Option<f32> {
        if !seconds.is_finite() || seconds <= 0.0 || seconds > 0.5 {
            *self = default();
            return None;
        }
        self.elapsed += seconds;
        self.frames += 1;
        if self.elapsed < 1.0 {
            return None;
        }
        let fps = self.frames as f32 / self.elapsed;
        self.elapsed = 0.0;
        self.frames = 0;
        self.samples = self.samples.saturating_add(1);
        Some(fps)
    }
}

/// On both eyes' cameras: they show the player the world in the world camera's
/// place.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct EyeCamera;

/// On the left eye's camera: what the two eyes see together.
#[derive(Component, Clone, Copy, Debug)]
pub struct BothSee {
    pub view: bevy::shape::ViewFrustum,
    /// Whether they face the same way. Some headsets turn them a little apart.
    pub parallel: bool,
}

pub use blockloom_core::grab::Hand;

/// One controller, in the player's space. Its last known place while lost.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HandPose {
    pub tracked: bool,
    /// Where it is held.
    pub grip: Transform,
    /// Where it points, along -Z.
    pub aim: Transform,
    /// How far its trigger is pulled, 0 to 1.
    pub trigger: f32,
    /// How far its grip is squeezed, 0 to 1.
    pub squeeze: f32,
    /// How far its stick leans, while the interface doesn't want it.
    pub stick: Vec2,
    /// How far each finger is bent, 0 to 1, thumb first.
    pub fingers: [f32; 5],
    /// Whether it is a hand with no controller.
    pub bare: bool,
}

/// The headset player's space, and them in it. Only with a headset.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct PlayerSpace {
    /// Where the space stands in the world.
    pub root: Transform,
    pub head: Transform,
    pub left: HandPose,
    pub right: HandPose,
    /// How high the floor of their room is in it, once the headset says.
    pub floor: Option<f32>,
    /// How far they have walked around their room, turned into the world.
    pub walked: [f32; 2],
    /// How high their eyes are over their floor; 0 while they play seated.
    pub height: f32,
    /// How many times their space has jumped of their own doing.
    pub jumps: u32,
    /// What the simulation calls the middle of their space, while they stand
    /// as an actor.
    pub origin: Option<Vec3>,
    /// They see the room they are in behind the game.
    pub room: bool,
}

/// Where `PlayerSpace` stands this frame is settled.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Stood;

impl PlayerSpace {
    pub fn hand(&self, hand: Hand) -> &HandPose {
        match hand {
            Hand::Left => &self.left,
            Hand::Right => &self.right,
        }
    }

    pub fn hand_mut(&mut self, hand: Hand) -> &mut HandPose {
        match hand {
            Hand::Left => &mut self.left,
            Hand::Right => &mut self.right,
        }
    }

    /// What blocks and scripts read of it.
    pub fn sense(&self) -> VrSense {
        let pose = |tracked, at: Transform, along: Transform| {
            let at = self.root * at;
            VrPoseSense {
                tracked,
                position: at.translation.to_array(),
                forward: (self.root * along).forward().to_array(),
                rotation: at.rotation.normalize().to_array(),
                ..default()
            }
        };
        let hand = |hand: &HandPose| VrPoseSense {
            grip: hand.squeeze,
            trigger: hand.trigger,
            stick: hand.stick.to_array(),
            fingers: hand.fingers,
            bare: hand.bare,
            ..pose(hand.tracked, hand.grip, hand.aim)
        };
        VrSense {
            on: true,
            room: self.room,
            head: pose(true, self.head, self.head),
            left: hand(&self.left),
            right: hand(&self.right),
            walked: self.walked,
            height: self.height,
            jumps: self.jumps,
            origin: self.origin.map(|at| at.to_array()),
        }
    }
}

/// The gamepad the headset's controllers make together.
#[derive(Component)]
pub struct HandPad;

/// Rumbles one controller, or both: `strength` 0 to 1, and 0 stops it.
#[derive(Event, Clone, Copy, Debug)]
pub struct Buzz {
    pub hand: Option<Hand>,
    pub strength: f32,
    pub seconds: f32,
}

/// Present when this world can draw to a headset, whether or not one is on.
#[derive(Resource)]
struct Fitted;

/// Whether this launch asks for a headset: `--xr`, or `BLOCKLOOM_XR=1`.
pub fn asked() -> bool {
    std::env::args().skip(1).any(|arg| arg == "--xr")
        || std::env::var("BLOCKLOOM_XR").is_ok_and(|value| value == "1")
}

/// What a player hears when they ask for a headset and none is there.
pub const NO_ANSWER: &str = if cfg!(target_os = "android") {
    "No VR headset answered, so the game runs flat: this build is for a headset that runs its own games, like a Quest, so turn VR headset off in Project settings, Android, to build it for a phone"
} else if cfg!(target_os = "linux") {
    "No VR headset answered, so the game runs flat: install the OpenXR loader (libopenxr-loader1 or openxr), start SteamVR, WiVRn or another OpenXR runtime, connect the headset, then run it again"
} else {
    "No VR headset answered, so the game runs flat: start SteamVR or another OpenXR runtime, connect the headset, then run it again"
};

/// Why a headset can't show this world, before asking for one.
pub fn refusal(mode: Mode) -> Option<&'static str> {
    if cfg!(not(any(
        windows,
        target_os = "linux",
        target_os = "android"
    ))) {
        Some(
            "VR needs a Windows, Linux, web or standalone headset player: run this game on a PC with the headset connected, or in the headset's own browser",
        )
    } else if cfg!(not(feature = "xr")) {
        Some("This player was built without VR: build it with `--features xr`")
    } else if !mode.is_3d() {
        Some("VR needs a 3D scene: switch the project to 3D")
    } else {
        None
    }
}

/// How asking for a headset went: why this world plays flat after all, or
/// nothing when the headset shows it.
#[derive(Resource, Clone, Debug)]
pub struct Answer(pub Option<String>);

/// Tells the editor that started this world for a headset.
pub fn announce(answer: Option<Res<Answer>>) {
    if let Some(answer) = answer {
        crate::bridge::send(&blockloom_protocol::RuntimeMessage::Headset {
            problem: answer.0.clone(),
        });
    }
}

/// Adds Bevy's plugins, drawing for a headset when `on`. Says whether a
/// headset answered. A browser's player puts one on later, from the page.
pub fn add_plugins(app: &mut App, plugins: PluginGroupBuilder, title: &str, on: bool) -> bool {
    #[cfg(headset)]
    if on {
        #[cfg(target_arch = "wasm32")]
        let found = web::add_plugins(app, plugins);
        #[cfg(not(target_arch = "wasm32"))]
        let found = native::add_plugins(app, plugins, title);
        if found {
            app.insert_resource(Fitted);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if found {
            app.init_resource::<Headset>()
                .init_resource::<PlayerSpace>();
        } else {
            warn!("{NO_ANSWER}");
        }
        return found;
    }
    let _ = (title, on);
    app.add_plugins(plugins);
    false
}

/// The systems that keep the eyes on the world camera. After the world's own.
pub fn register(app: &mut App) {
    if app.world().contains_resource::<Fitted>() {
        stand::register(app);
        veil::register(app);
        mirror::register(app);
    }
    #[cfg(headset)]
    if app.world().contains_resource::<Fitted>() {
        #[cfg(not(target_arch = "wasm32"))]
        native::register(app);
        #[cfg(target_arch = "wasm32")]
        web::register(app);
        eyes::register(app);
        sun::register(app);
        pair::register(app);
        edges::register(app);
    }
    let _ = app;
}

/// Takes out what is uncomfortable in a headset, and what is worked out from
/// one flat picture and so differs between the eyes.
pub fn comfort(environment: &mut crate::environment::Environment) {
    environment.ao = false;
    let post = &mut environment.post;
    post.motion_blur.enabled = false;
    post.depth_of_field.enabled = false;
    post.ssr.enabled = false;
    post.vignette_strength = 0.0;
    post.chromatic_aberration = 0.0;
    post.grain.intensity = 0.0;
}

/// Where the player's space stands in the world: at the game's camera, turned
/// its way, but always level. A tilted horizon makes people sick.
pub fn level(camera: &Transform) -> Transform {
    let forward = camera.rotation * Vec3::NEG_Z;
    let up = camera.rotation * Vec3::Y;
    // Looking straight up or down, the top of the view still points somewhere.
    let ahead = if forward.xz().length_squared() > 1e-4 {
        forward
    } else {
        up * -forward.y.signum()
    };
    let yaw = f32::atan2(-ahead.x, -ahead.z);
    Transform::from_translation(camera.translation).with_rotation(Quat::from_rotation_y(yaw))
}

/// The head, midway between two eyes.
fn between(left: &Transform, right: &Transform) -> Transform {
    Transform::from_translation(left.translation.midpoint(right.translation))
        .with_rotation(left.rotation.slerp(right.rotation, 0.5))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looking(at: Vec3) -> Transform {
        Transform::from_xyz(1.0, 2.0, 3.0)
            .looking_at(Vec3::new(1.0, 2.0, 3.0) + at, at.any_orthogonal_vector())
    }

    #[test]
    fn the_players_space_is_level_and_faces_the_cameras_way() {
        let camera =
            Transform::from_xyz(1.0, 2.0, 3.0).looking_to(Vec3::new(1.0, -2.0, 0.0), Vec3::Y);
        let space = level(&camera);
        assert_eq!(space.translation, camera.translation);
        assert!(space.up().abs_diff_eq(Vec3::Y, 1e-5));
        assert!(space.forward().abs_diff_eq(Vec3::X, 1e-5));
    }

    #[test]
    fn a_camera_looking_straight_down_still_gives_a_level_space() {
        for at in [Vec3::NEG_Y, Vec3::Y] {
            let space = level(&looking(at));
            assert!(space.is_finite());
            assert!(space.up().abs_diff_eq(Vec3::Y, 1e-5));
        }
        // A top-down view faces the way the top of its picture points.
        let down = Transform::default().looking_to(Vec3::NEG_Y, Vec3::X);
        assert!(level(&down).forward().abs_diff_eq(Vec3::X, 1e-4));
    }

    #[test]
    fn blocks_read_the_hands_in_the_world() {
        let player = PlayerSpace {
            root: Transform::from_xyz(10.0, 0.0, 0.0)
                .with_rotation(Quat::from_rotation_y(std::f32::consts::PI)),
            left: HandPose {
                tracked: true,
                grip: Transform::from_xyz(0.0, 1.0, -0.5),
                ..default()
            },
            ..default()
        };
        let sense = player.sense();
        assert!(sense.on && sense.left.tracked && !sense.right.tracked);
        assert!(Vec3::from_array(sense.left.position).abs_diff_eq(Vec3::new(10.0, 1.0, 0.5), 1e-5));
        assert!(Vec3::from_array(sense.left.forward).abs_diff_eq(Vec3::Z, 1e-5));
    }

    #[test]
    fn the_head_is_between_the_eyes() {
        let head = between(
            &Transform::from_xyz(-0.03, 1.6, 0.0),
            &Transform::from_xyz(0.03, 1.6, 0.0),
        );
        assert!(head.translation.abs_diff_eq(Vec3::new(0.0, 1.6, 0.0), 1e-6));
        assert_eq!(head.rotation, Quat::IDENTITY);
    }
}
