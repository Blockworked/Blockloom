//! The controllers, or the bare hands in their place (`bare`): tracked hands, and one gamepad made of their buttons, so
//! a game with gamepad bindings, rumble and menu navigation needs nothing new.
//! `controls` reads OpenXR's and `web` a browser's.

use super::bare;
use crate::engine::Engine;
use crate::grab::worn::worn;
use crate::panels::{Aimed, ON_TOP, aim_hands};
use crate::vr_player::OwnSeat;
use crate::vr_seen::Plain as Look;
use crate::xr::{Hand, HandPad, PlayerSpace};
use bevy::camera::visibility::VisibilitySystems;
use bevy::input::InputSystems;
use bevy::input::gamepad::{
    GamepadAxis, GamepadButton, GamepadConnection, GamepadConnectionEvent,
    RawGamepadAxisChangedEvent, RawGamepadButtonChangedEvent, RawGamepadEvent,
};
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::input::touch::TouchPhase;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use bevy_mod_xr::session::XrTracker;
use bevy_mod_xr::spaces::XrSpaceLocationFlags;

/// Reading the hands and everything made of them, each frame.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hands;

/// Where [`Feel`] is read from the controllers.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Felt;

/// How far a stick leans before it scrolls, and how fast it does held over.
const STICK_REST: f32 = 0.15;
const SCROLL_SPEED: f32 = 900.0;

/// One controller's buttons this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub on: bool,
    pub stick: Vec2,
    pub stick_click: bool,
    pub trigger: f32,
    pub squeeze: f32,
    pub lower: bool,
    pub upper: bool,
    pub menu: bool,
}

/// The two controllers as one gamepad, laid out the way a gamepad is held.
fn as_gamepad(left: &Held, right: &Held) -> ([(GamepadButton, f32); 12], [(GamepadAxis, f32); 4]) {
    let on = |held: bool| f32::from(u8::from(held));
    (
        [
            (GamepadButton::South, on(right.lower)),
            (GamepadButton::East, on(right.upper)),
            (GamepadButton::West, on(left.lower)),
            (GamepadButton::North, on(left.upper)),
            (GamepadButton::LeftTrigger, left.squeeze),
            (GamepadButton::RightTrigger, right.squeeze),
            (GamepadButton::LeftTrigger2, left.trigger),
            (GamepadButton::RightTrigger2, right.trigger),
            (GamepadButton::LeftThumb, on(left.stick_click)),
            (GamepadButton::RightThumb, on(right.stick_click)),
            (GamepadButton::Start, on(left.menu)),
            (GamepadButton::Select, on(right.menu)),
        ],
        [
            (GamepadAxis::LeftStickX, left.stick.x),
            (GamepadAxis::LeftStickY, left.stick.y),
            (GamepadAxis::RightStickX, right.stick.x),
            (GamepadAxis::RightStickY, right.stick.y),
        ],
    )
}

/// Both controllers' buttons this frame, left then right.
#[derive(Resource, Default)]
pub struct Feel(pub [Held; 2]);

/// The plain controller drawn in a hand that wears nothing of the game's.
#[derive(Component, Clone)]
struct Plain(Hand);

/// Where a controller is held, and where it points.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
#[require(Transform)]
pub enum Tracked {
    Grip(Hand),
    Aim(Hand),
}

pub fn register(app: &mut App) {
    app.world_mut().spawn(HandPad);
    super::keyboard::register(app);
    app.init_resource::<Feel>()
        .configure_sets(PreUpdate, Hands.before(InputSystems))
        .configure_sets(PreUpdate, Felt.in_set(Hands).after(place).before(aim_hands))
        .init_resource::<bare::Bare>()
        .add_systems(Startup, (spawn, bare::spawn))
        .add_systems(
            PreUpdate,
            (
                place.run_if(resource_exists::<PlayerSpace>),
                bare::settle
                    .after(Felt)
                    .run_if(resource_exists::<PlayerSpace>),
                aim_hands.run_if(resource_exists::<PlayerSpace>),
                super::keyboard::type_keys,
                press,
            )
                .chain()
                .in_set(Hands),
        )
        .add_systems(
            PostUpdate,
            (
                point
                    .run_if(resource_exists::<PlayerSpace>)
                    .before(TransformSystems::Propagate),
                bare::draw.before(TransformSystems::Propagate),
                undress
                    .run_if(resource_exists::<PlayerSpace>)
                    .before(VisibilitySystems::VisibilityPropagate),
            ),
        );
}

/// The two controllers, drawn as plain grips until a game draws its own.
fn spawn(
    mut commands: Commands,
    plain: Local<Look>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let light = materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 1.0, 1.0, 0.85),
        unlit: true,
        fog_enabled: false,
        alpha_mode: AlphaMode::Blend,
        // Over the panels, which are over the world.
        depth_bias: ON_TOP * 2.0,
        ..default()
    });
    for (beam, mesh) in [
        (Beam::Line, meshes.add(Cylinder::new(0.0015, 1.0))),
        (Beam::Dot, meshes.add(Sphere::new(0.006))),
    ] {
        commands.spawn((
            beam,
            // Hangs it on the player's space, like the hands.
            XrTracker,
            Mesh3d(mesh),
            MeshMaterial3d(light.clone()),
            Visibility::Hidden,
            NotShadowCaster,
        ));
    }
    for hand in Hand::BOTH {
        for tracked in [Tracked::Grip(hand), Tracked::Aim(hand)] {
            let mut entity = commands.spawn((
                tracked,
                XrTracker,
                XrSpaceLocationFlags::default(),
                Visibility::Hidden,
            ));
            if let Tracked::Grip(side) = tracked {
                entity.with_children(|hand| plain.hand(hand, Plain(side)));
            }
        }
    }
}

/// Notes where the hands are, in the player's space, and hides lost ones.
fn place(
    mut player: ResMut<PlayerSpace>,
    mut tracked: Query<(&Tracked, &Transform, &XrSpaceLocationFlags, &mut Visibility)>,
) {
    for (tracked, at, flags, mut visibility) in &mut tracked {
        let seen = flags.position_tracked && flags.rotation_tracked;
        match *tracked {
            Tracked::Grip(hand) => {
                let pose = player.hand_mut(hand);
                pose.tracked = seen;
                if seen {
                    pose.grip = *at;
                }
            }
            Tracked::Aim(hand) if seen => player.hand_mut(hand).aim = *at,
            Tracked::Aim(_) => {}
        }
        visibility.set_if_neq(if seen {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// Puts the plain controller away while the game dresses that hand itself,
/// and keeps what the player wears on their head out of their own eyes.
fn undress(
    engine: NonSend<Engine>,
    own: Res<OwnSeat>,
    mut plain: Query<(&Plain, &mut Visibility)>,
    mut actors: Query<&mut Visibility, Without<Plain>>,
) {
    let mut dressed = [false; 2];
    if engine.running {
        for worn in worn(&engine).filter(|worn| worn.spec.player == own.0) {
            match worn.spec.part.hand() {
                Some(hand) => dressed[hand.index()] = true,
                None => {
                    if let Ok(mut sight) = actors.get_mut(worn.entity) {
                        sight.set_if_neq(Visibility::Hidden);
                    }
                }
            }
        }
    }
    let [left, right] = dressed;
    for (Plain(hand), mut visibility) in &mut plain {
        let gone = match hand {
            Hand::Left => left,
            Hand::Right => right,
        };
        visibility.set_if_neq(if gone {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        });
    }
}

/// Presses the gamepad's buttons for the controllers'.
fn press(
    pads: Query<Entity, With<HandPad>>,
    feel: Res<Feel>,
    aimed: Res<Aimed>,
    time: Res<Time<Real>>,
    player: Option<ResMut<PlayerSpace>>,
    mut connected: Local<bool>,
    mut events: MessageWriter<RawGamepadEvent>,
    mut connections: MessageWriter<GamepadConnectionEvent>,
    mut wheel: MessageWriter<MouseWheel>,
) {
    let Ok(pad) = pads.single() else {
        return;
    };
    let [mut left, mut right] = feel.0;
    let pointing = match aimed.hand {
        Hand::Left => &mut left,
        Hand::Right => &mut right,
    };
    // A trigger pulled on a button is the interface's, and so is the stick
    // while it points at a list.
    if aimed.claimed {
        pointing.trigger = 0.0;
    }
    if aimed.scrolls {
        let y = std::mem::take(&mut pointing.stick).y;
        if y.abs() > STICK_REST {
            wheel.write(MouseWheel {
                unit: MouseScrollUnit::Pixel,
                x: 0.0,
                y: y * SCROLL_SPEED * time.delta_secs(),
                window: Entity::PLACEHOLDER,
                phase: TouchPhase::Moved,
            });
        }
    }
    if let Some(mut player) = player {
        (player.left.stick, player.right.stick) = (left.stick, right.stick);
    }
    let on = left.on || right.on;
    if *connected != on {
        *connected = on;
        let connection = if on {
            GamepadConnection::Connected {
                name: "VR controllers".into(),
                vendor_id: None,
                product_id: None,
            }
        } else {
            GamepadConnection::Disconnected
        };
        let event = GamepadConnectionEvent::new(pad, connection);
        // Bevy connects on the event itself and only passes the raw one on.
        events.write(event.clone().into());
        connections.write(event);
    }
    if !on {
        return;
    }
    // Sent whole every frame: Bevy keeps only what changed.
    let (buttons, axes) = as_gamepad(&left, &right);
    events.write_batch(
        buttons
            .into_iter()
            .map(|(button, value)| RawGamepadButtonChangedEvent::new(pad, button, value).into())
            .chain(
                axes.into_iter()
                    .map(|(axis, value)| RawGamepadAxisChangedEvent::new(pad, axis, value).into()),
            ),
    );
}

/// The line from the pointing hand to what it points at, and the dot there.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Beam {
    Line,
    Dot,
}

/// Shows where the pointing hand points, while that is something to click.
fn point(
    aimed: Res<Aimed>,
    player: Res<PlayerSpace>,
    mut beams: Query<(&Beam, &mut Transform, &mut Visibility)>,
) {
    for (beam, mut at, mut visibility) in &mut beams {
        visibility.set_if_neq(if aimed.at.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        let hand = player.hand(aimed.hand).aim;
        *at = match beam {
            // A unit cylinder stands along Y.
            Beam::Line => Transform {
                translation: hand * Vec3::new(0.0, 0.0, -aimed.reach * 0.5),
                rotation: hand.rotation * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                scale: Vec3::new(1.0, aimed.reach, 1.0),
            },
            // Sized to look the same however far off it is.
            Beam::Dot => Transform::from_translation(hand * Vec3::new(0.0, 0.0, -aimed.reach))
                .with_scale(Vec3::splat(aimed.reach.max(0.1))),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hands_have_poses_before_a_native_session_attaches() {
        let mut world = World::new();
        for hand in Hand::BOTH {
            for pose in [Tracked::Grip(hand), Tracked::Aim(hand)] {
                let entity = world.spawn(pose);
                assert!(entity.contains::<Transform>());
                assert!(entity.contains::<GlobalTransform>());
            }
        }
    }

    #[test]
    fn the_controllers_lie_where_a_gamepads_controls_do() {
        let left = Held {
            on: true,
            stick: Vec2::new(-1.0, 0.5),
            menu: true,
            lower: true,
            ..default()
        };
        let right = Held {
            on: true,
            trigger: 0.7,
            squeeze: 0.2,
            lower: true,
            ..default()
        };
        let (buttons, axes) = as_gamepad(&left, &right);
        let button = |wanted| buttons.iter().find(|(b, _)| *b == wanted).unwrap().1;
        assert_eq!(button(GamepadButton::South), 1.0);
        assert_eq!(button(GamepadButton::West), 1.0);
        assert_eq!(button(GamepadButton::East), 0.0);
        assert_eq!(button(GamepadButton::RightTrigger2), 0.7);
        assert_eq!(button(GamepadButton::RightTrigger), 0.2);
        assert_eq!(button(GamepadButton::Start), 1.0);
        assert_eq!(axes[0], (GamepadAxis::LeftStickX, -1.0));
        assert_eq!(axes[3], (GamepadAxis::RightStickY, 0.0));
    }
}
