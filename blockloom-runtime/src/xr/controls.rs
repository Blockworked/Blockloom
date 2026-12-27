//! The OpenXR controllers: what each kind calls its controls, and reading
//! them into what `hands` makes a gamepad of.

use super::Buzz;
use super::hands::{Feel, Felt, Held, Tracked};
use crate::xr::Hand;
use bevy::prelude::*;
use bevy_mod_openxr::action_binding::{OxrSendActionBindings, OxrSuggestActionBinding};
use bevy_mod_openxr::action_set_attaching::OxrAttachActionSet;
use bevy_mod_openxr::action_set_syncing::{OxrActionSetSyncSet, OxrSyncActionSet};
use bevy_mod_openxr::exts::OxrEnabledExtensions;
use bevy_mod_openxr::openxr_session_running;
use bevy_mod_openxr::resources::OxrInstance;
use bevy_mod_openxr::session::OxrSession;
use bevy_mod_xr::session::XrSessionCreated;
use bevy_mod_xr::spaces::XrSpaceSyncSet;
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
#[derive(Clone, Copy)]
struct Profile {
    path: &'static str,
    both: &'static [(Control, &'static str)],
    left: &'static [(Control, &'static str)],
    right: &'static [(Control, &'static str)],
}

const TOUCH: Profile = Profile {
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
};

const PROFILES: &[Profile] = &[
    TOUCH,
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
}

impl Controls {
    fn new(instance: &openxr::Instance) -> openxr::Result<Self> {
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

/// Says whether the controllers can be read.
pub fn register(app: &mut App) -> bool {
    let controls = match Controls::new(app.world().resource::<OxrInstance>()) {
        Ok(controls) => controls,
        Err(error) => {
            warn!("VR controllers can't be read, so use a gamepad or the keyboard: {error}");
            return false;
        }
    };
    app.insert_resource(controls)
        .configure_sets(
            PreUpdate,
            super::hands::Hands
                .after(OxrActionSetSyncSet)
                .after(XrSpaceSyncSet)
                .run_if(openxr_session_running),
        )
        .add_systems(OxrSendActionBindings, suggest)
        .add_systems(XrSessionCreated, (attach, track))
        .add_systems(
            PreUpdate,
            (
                sync.before(OxrActionSetSyncSet)
                    .run_if(openxr_session_running),
                feel.in_set(Felt),
            ),
        )
        .add_observer(buzz);
    true
}

fn profiles(plus: bool, pro: bool) -> impl Iterator<Item = Profile> {
    PROFILES
        .iter()
        .copied()
        .chain(plus.then_some(Profile {
            path: "/interaction_profiles/meta/touch_controller_plus",
            ..TOUCH
        }))
        .chain(pro.then_some(Profile {
            path: "/interaction_profiles/facebook/touch_controller_pro",
            ..TOUCH
        }))
}

fn suggest(
    controls: Res<Controls>,
    enabled: Res<OxrEnabledExtensions>,
    mut bindings: MessageWriter<OxrSuggestActionBinding>,
) {
    for profile in profiles(
        enabled.meta_touch_controller_plus,
        enabled.fb_touch_controller_pro,
    ) {
        for (control, path) in paths(&profile) {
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

/// Has the headset follow both controllers. A new session makes new spaces.
fn track(
    mut commands: Commands,
    controls: Res<Controls>,
    session: Res<OxrSession>,
    tracked: Query<(Entity, &Tracked)>,
) {
    for (entity, tracked) in &tracked {
        let (hand, action) = match *tracked {
            Tracked::Grip(hand) => (hand, &controls.grip),
            Tracked::Aim(hand) => (hand, &controls.aim),
        };
        let path = controls.hands[hand.index()];
        match session.create_action_space(action, path, Isometry3d::IDENTITY) {
            Ok(space) => {
                commands.entity(entity).insert(space);
            }
            Err(error) => warn!("A VR controller can't be tracked: {error}"),
        }
    }
}

/// Reads the controllers' buttons.
fn feel(controls: Res<Controls>, session: Res<OxrSession>, mut feel: ResMut<Feel>) {
    feel.0 = controls.hands.map(|hand| controls.held(&session, hand));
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
        assert_eq!(profiles(false, false).count(), PROFILES.len());
        assert_eq!(profiles(true, true).count(), PROFILES.len() + 2);
        for profile in profiles(true, true) {
            let paths = paths(&profile);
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
}
