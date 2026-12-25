//! The controllers: tracked hands, and one gamepad made of their buttons, so
//! a game with gamepad bindings, rumble and menu navigation needs nothing new.

use crate::engine::Engine;
use crate::grab::worn::worn;
use crate::panels::{Aimed, ON_TOP, aim_hands};
use crate::xr::{Buzz, Hand, HandPad, PlayerSpace};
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
use bevy_mod_openxr::action_binding::{OxrSendActionBindings, OxrSuggestActionBinding};
use bevy_mod_openxr::action_set_attaching::OxrAttachActionSet;
use bevy_mod_openxr::action_set_syncing::{OxrActionSetSyncSet, OxrSyncActionSet};
use bevy_mod_openxr::openxr_session_running;
use bevy_mod_openxr::resources::OxrInstance;
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_xr::session::{XrSessionCreated, XrTracker};
use bevy_mod_xr::spaces::{XrSpaceLocationFlags, XrSpaceSyncSet};
use openxr::{Action, ActionInput, ActionSet, Haptic, HapticVibration, Path, Posef, Vector2f};

/// A control every controller has under some name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Grip,
    Aim,
    Stick,
    StickClick,
    Trigger,
    Squeeze,
    /// A or X, the button under the thumb.
    Lower,
    /// B or Y.
    Upper,
    Menu,
    Buzz,
}
use Control::*;

/// Controls both hands have in the same place.
const POSES: &[(Control, &str)] = &[
    (Grip, "input/grip/pose"),
    (Aim, "input/aim/pose"),
    (Buzz, "output/haptic"),
];

/// What each kind of controller calls them: both hands, then the left's own
/// and the right's own. One path a runtime doesn't know loses it the profile.
struct Profile {
    path: &'static str,
    both: &'static [(Control, &'static str)],
    left: &'static [(Control, &'static str)],
    right: &'static [(Control, &'static str)],
}

const PROFILES: &[Profile] = &[
    // Quest, and Rift.
    Profile {
        path: "/interaction_profiles/oculus/touch_controller",
        both: &[
            (Stick, "input/thumbstick"),
            (StickClick, "input/thumbstick/click"),
            (Trigger, "input/trigger/value"),
            (Squeeze, "input/squeeze/value"),
        ],
        left: &[
            (Lower, "input/x/click"),
            (Upper, "input/y/click"),
            (Menu, "input/menu/click"),
        ],
        right: &[(Lower, "input/a/click"), (Upper, "input/b/click")],
    },
    Profile {
        path: "/interaction_profiles/valve/index_controller",
        both: &[
            (Stick, "input/thumbstick"),
            (StickClick, "input/thumbstick/click"),
            (Trigger, "input/trigger/value"),
            (Squeeze, "input/squeeze/value"),
            (Lower, "input/a/click"),
            (Upper, "input/b/click"),
        ],
        left: &[],
        right: &[],
    },
    // Windows Mixed Reality. Its touchpad stands in for the A button.
    Profile {
        path: "/interaction_profiles/microsoft/motion_controller",
        both: &[
            (Stick, "input/thumbstick"),
            (StickClick, "input/thumbstick/click"),
            (Trigger, "input/trigger/value"),
            (Squeeze, "input/squeeze/click"),
            (Lower, "input/trackpad/click"),
            (Menu, "input/menu/click"),
        ],
        left: &[],
        right: &[],
    },
    // The Vive wand: the touchpad is the stick.
    Profile {
        path: "/interaction_profiles/htc/vive_controller",
        both: &[
            (Stick, "input/trackpad"),
            (StickClick, "input/trackpad/click"),
            (Trigger, "input/trigger/value"),
            (Squeeze, "input/squeeze/click"),
            (Menu, "input/menu/click"),
        ],
        left: &[],
        right: &[],
    },
    // Anything else has at least these two.
    Profile {
        path: "/interaction_profiles/khr/simple_controller",
        both: &[(Trigger, "input/select/click"), (Menu, "input/menu/click")],
        left: &[],
        right: &[],
    },
];

const HANDS: [(Hand, &str); 2] = [
    (Hand::Left, "/user/hand/left"),
    (Hand::Right, "/user/hand/right"),
];

/// How far a stick leans before it scrolls, and how fast it does held over.
const STICK_REST: f32 = 0.15;
const SCROLL_SPEED: f32 = 900.0;

/// Every control a profile binds, with its whole path.
fn paths(profile: &Profile) -> Vec<(Control, String)> {
    HANDS
        .iter()
        .flat_map(|(hand, user)| {
            let own = match hand {
                Hand::Left => profile.left,
                Hand::Right => profile.right,
            };
            POSES
                .iter()
                .chain(profile.both)
                .chain(own)
                .map(move |(control, path)| (*control, format!("{user}/{path}")))
        })
        .collect()
}

#[derive(Resource)]
struct Controls {
    set: ActionSet,
    hands: [Path; 2],
    grip: Action<Posef>,
    aim: Action<Posef>,
    stick: Action<Vector2f>,
    stick_click: Action<bool>,
    trigger: Action<f32>,
    squeeze: Action<f32>,
    lower: Action<bool>,
    upper: Action<bool>,
    menu: Action<bool>,
    buzz: Action<Haptic>,
    pad: Entity,
}

impl Controls {
    fn new(instance: &openxr::Instance, pad: Entity) -> openxr::Result<Self> {
        let hands = [
            instance.string_to_path(HANDS[0].1)?,
            instance.string_to_path(HANDS[1].1)?,
        ];
        let set = instance.create_action_set("game", "Game", 0)?;
        Ok(Self {
            grip: set.create_action("grip", "Hand", &hands)?,
            aim: set.create_action("aim", "Pointing", &hands)?,
            stick: set.create_action("stick", "Stick", &hands)?,
            stick_click: set.create_action("stick_click", "Stick press", &hands)?,
            trigger: set.create_action("trigger", "Trigger", &hands)?,
            squeeze: set.create_action("squeeze", "Grip", &hands)?,
            lower: set.create_action("lower", "A or X", &hands)?,
            upper: set.create_action("upper", "B or Y", &hands)?,
            menu: set.create_action("menu", "Menu", &hands)?,
            buzz: set.create_action("buzz", "Rumble", &hands)?,
            hands,
            set,
            pad,
        })
    }

    fn raw(&self, control: Control) -> openxr::sys::Action {
        match control {
            Grip => self.grip.as_raw(),
            Aim => self.aim.as_raw(),
            Stick => self.stick.as_raw(),
            StickClick => self.stick_click.as_raw(),
            Trigger => self.trigger.as_raw(),
            Squeeze => self.squeeze.as_raw(),
            Lower => self.lower.as_raw(),
            Upper => self.upper.as_raw(),
            Menu => self.menu.as_raw(),
            Buzz => self.buzz.as_raw(),
        }
    }

    fn held(&self, session: &OxrSession, hand: Path) -> Held {
        fn now<T: ActionInput + Default>(
            action: &Action<T>,
            session: &OxrSession,
            hand: Path,
        ) -> Option<T> {
            let state = action.state(session, hand).ok()?;
            state.is_active.then_some(state.current_state)
        }
        let trigger = now(&self.trigger, session, hand);
        let stick = now(&self.stick, session, hand).unwrap_or_default();
        Held {
            // Every profile binds the trigger.
            on: trigger.is_some(),
            stick: Vec2::new(stick.x, stick.y),
            stick_click: now(&self.stick_click, session, hand).unwrap_or_default(),
            trigger: trigger.unwrap_or_default(),
            squeeze: now(&self.squeeze, session, hand).unwrap_or_default(),
            lower: now(&self.lower, session, hand).unwrap_or_default(),
            upper: now(&self.upper, session, hand).unwrap_or_default(),
            menu: now(&self.menu, session, hand).unwrap_or_default(),
        }
    }
}

/// One controller's buttons this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Held {
    on: bool,
    stick: Vec2,
    stick_click: bool,
    trigger: f32,
    squeeze: f32,
    lower: bool,
    upper: bool,
    menu: bool,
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
struct Feel([Held; 2]);

/// The plain controller drawn in a hand that wears nothing of the game's.
#[derive(Component)]
struct Plain(Hand);

/// Where a controller is held, and where it points.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum Tracked {
    Grip(Hand),
    Aim(Hand),
}

pub fn register(app: &mut App) {
    let pad = app.world_mut().spawn(HandPad).id();
    let controls = Controls::new(app.world().resource::<OxrInstance>(), pad);
    let controls = match controls {
        Ok(controls) => controls,
        Err(error) => {
            warn!("VR controllers can't be read, so use a gamepad or the keyboard: {error}");
            return;
        }
    };
    super::keyboard::register(app);
    app.insert_resource(controls)
        .add_systems(OxrSendActionBindings, suggest)
        .add_systems(XrSessionCreated, (attach, spawn))
        .add_systems(
            PreUpdate,
            (
                sync.before(OxrActionSetSyncSet),
                (place, feel, aim_hands, super::keyboard::type_keys, press)
                    .chain()
                    .after(OxrActionSetSyncSet)
                    .after(XrSpaceSyncSet)
                    .before(InputSystems),
            )
                .run_if(openxr_session_running),
        )
        .add_systems(
            PostUpdate,
            (
                point.before(TransformSystems::Propagate),
                bare.before(VisibilitySystems::VisibilityPropagate),
            ),
        )
        .init_resource::<Feel>()
        .add_observer(buzz);
}

fn suggest(controls: Res<Controls>, mut bindings: MessageWriter<OxrSuggestActionBinding>) {
    for profile in PROFILES {
        for (control, path) in paths(profile) {
            bindings.write(OxrSuggestActionBinding {
                action: controls.raw(control),
                interaction_profile: profile.path.into(),
                bindings: vec![path.into()],
            });
        }
    }
}

fn attach(controls: Res<Controls>, mut sets: MessageWriter<OxrAttachActionSet>) {
    sets.write(OxrAttachActionSet(controls.set.clone()));
}

fn sync(controls: Res<Controls>, mut sets: MessageWriter<OxrSyncActionSet>) {
    sets.write(OxrSyncActionSet(controls.set.clone()));
}

/// The two controllers, drawn as plain grips until a game draws its own.
fn spawn(
    mut commands: Commands,
    controls: Res<Controls>,
    session: Res<OxrSession>,
    old: Query<Entity, Or<(With<Tracked>, With<Beam>)>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // A new session makes new spaces.
    for entity in &old {
        commands.entity(entity).despawn();
    }
    let handle = meshes.add(Capsule3d::new(0.016, 0.08));
    let head = meshes.add(Sphere::new(0.024));
    let dark = materials.add(StandardMaterial {
        base_color: Color::srgb(0.13, 0.14, 0.16),
        perceptual_roughness: 0.6,
        ..default()
    });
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
    for ((hand, _), path) in HANDS.into_iter().zip(controls.hands) {
        for (tracked, action) in [
            (Tracked::Grip(hand), &controls.grip),
            (Tracked::Aim(hand), &controls.aim),
        ] {
            let space = match session.create_action_space(action, path, Isometry3d::IDENTITY) {
                Ok(space) => space,
                Err(error) => {
                    warn!("A VR controller can't be tracked: {error}");
                    continue;
                }
            };
            let mut entity = commands.spawn((tracked, space, Visibility::Hidden));
            if let Tracked::Grip(side) = tracked {
                // A grip's -Z runs up through the closed hand.
                entity.with_children(|hand| {
                    hand.spawn((
                        Plain(side),
                        Mesh3d(handle.clone()),
                        MeshMaterial3d(dark.clone()),
                        Transform::from_rotation(Quat::from_rotation_x(
                            -std::f32::consts::FRAC_PI_2,
                        )),
                        NotShadowCaster,
                    ));
                    hand.spawn((
                        Plain(side),
                        Mesh3d(head.clone()),
                        MeshMaterial3d(dark.clone()),
                        Transform::from_xyz(0.0, 0.0, -0.05),
                        NotShadowCaster,
                    ));
                });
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

/// Puts the plain controller away while the game dresses that hand itself.
fn bare(engine: NonSend<Engine>, mut plain: Query<(&Plain, &mut Visibility)>) {
    let dressed = |hand| engine.running && worn(&engine).any(|(_, _, spec)| spec.hand == hand);
    let [left, right] = Hand::BOTH.map(dressed);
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

/// Reads the controllers' buttons.
fn feel(
    controls: Res<Controls>,
    session: Res<OxrSession>,
    mut feel: ResMut<Feel>,
    mut player: ResMut<PlayerSpace>,
) {
    feel.0 = controls.hands.map(|hand| controls.held(&session, hand));
    let player = &mut *player;
    for (pose, held) in [&mut player.left, &mut player.right]
        .into_iter()
        .zip(feel.0)
    {
        pose.trigger = held.trigger;
        pose.squeeze = held.squeeze;
    }
}

/// Presses the gamepad's buttons for the controllers'.
fn press(
    controls: Res<Controls>,
    feel: Res<Feel>,
    aimed: Res<Aimed>,
    time: Res<Time<Real>>,
    mut connected: Local<bool>,
    mut events: MessageWriter<RawGamepadEvent>,
    mut connections: MessageWriter<GamepadConnectionEvent>,
    mut wheel: MessageWriter<MouseWheel>,
) {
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
        let event = GamepadConnectionEvent::new(controls.pad, connection);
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
            .map(|(button, value)| {
                RawGamepadButtonChangedEvent::new(controls.pad, button, value).into()
            })
            .chain(axes.into_iter().map(|(axis, value)| {
                RawGamepadAxisChangedEvent::new(controls.pad, axis, value).into()
            })),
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

fn buzz(on: On<Buzz>, controls: Res<Controls>, session: Option<Res<OxrSession>>) {
    let Some(session) = session else {
        return;
    };
    let strength = on.strength.clamp(0.0, 1.0);
    for ((hand, _), path) in HANDS.into_iter().zip(controls.hands) {
        if on.hand.is_some_and(|only| only != hand) {
            continue;
        }
        let done = if strength <= 0.0 || on.seconds <= 0.0 {
            controls.buzz.stop_feedback(&session, path)
        } else {
            let nanos = f64::from(on.seconds.min(60.0)) * 1e9;
            controls.buzz.apply_feedback(
                &session,
                path,
                &HapticVibration::new()
                    .amplitude(strength)
                    .frequency(openxr::FREQUENCY_UNSPECIFIED)
                    .duration(openxr::Duration::from_nanos(nanos as i64)),
            )
        };
        // A controller put down can't buzz, and that's no news.
        if let Err(error) = done {
            debug!("The {hand:?} VR controller didn't rumble: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_profile_tracks_points_buzzes_and_clicks_with_both_hands() {
        for profile in PROFILES {
            let paths = paths(profile);
            for (_, user) in HANDS {
                for control in [Grip, Aim, Buzz, Trigger] {
                    assert_eq!(
                        paths
                            .iter()
                            .filter(|(c, path)| *c == control && path.starts_with(user))
                            .count(),
                        1,
                        "{} {control:?} {user}",
                        profile.path
                    );
                }
            }
            let mut unique: Vec<_> = paths.iter().map(|(_, path)| path).collect();
            unique.sort();
            unique.dedup();
            assert_eq!(unique.len(), paths.len(), "{}", profile.path);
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
