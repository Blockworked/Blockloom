//! Hands without controllers: where the headset sees each joint becomes a
//! hold, a pointer, a grip and a trigger, so whatever a controller does, a
//! fist and a pinch do too. `native` reads the joints from OpenXR and `web`
//! from a browser; both name them alike.

use super::PlayerSpace;
use super::hands::{Feel, Held};
use crate::engine::Engine;
use crate::grab::worn::worn;
use crate::vr_player::OwnSeat;
use crate::xr::Hand;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy_mod_xr::hands::HandBone;
use bevy_mod_xr::session::XrTracker;
use std::f32::consts::PI;

/// How many joints a hand has, the wrist and up, in `HandBone`'s order. Its
/// palm is worked out here, since browsers have none.
pub const JOINTS: usize = 26;

/// A joint in the player's space: where it is and how thick the finger is
/// there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Joint {
    pub at: Vec3,
    pub radius: f32,
}

/// A hand as the headset sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub joints: [Joint; JOINTS],
    /// Where the headset says it points, if it does.
    pub aim: Option<Transform>,
}

/// Both hands, left then right, while the headset sees them.
#[derive(Resource, Default)]
pub struct Bare(pub [Option<Seen>; 2]);

/// What a hand is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Doing {
    /// As a controller in it would be held.
    grip: Transform,
    fingers: [f32; 5],
    fist: f32,
    /// How close the thumb and index finger are to touching.
    pinch: f32,
}

/// What a hand was up to until now.
#[derive(Clone, Copy, Debug, Default)]
pub struct Habit {
    /// It is a bare hand until a controller says otherwise.
    bare: bool,
    /// Its fist has had the index finger out, so bending it pulls a trigger.
    /// One that closed with the rest is only holding on.
    ready: bool,
}

impl Habit {
    /// How far the trigger is pulled: by a pinch, or in a fist by the index
    /// finger.
    fn pull(&mut self, doing: &Doing) -> f32 {
        let index = doing.fingers[1];
        if doing.fist < 0.5 {
            self.ready = false;
            return doing.pinch;
        }
        self.ready |= index < 0.4;
        if self.ready {
            share(index, 0.4, 0.75)
        } else {
            0.0
        }
    }
}

/// From 0 at `low` to 1 at `high`, either way round.
fn share(value: f32, low: f32, high: f32) -> f32 {
    ((value - low) / (high - low)).clamp(0.0, 1.0)
}

impl Seen {
    fn at(&self, bone: HandBone) -> Vec3 {
        self.joints[bone as usize].at
    }

    /// How far a finger bends from its knuckle on, 0 straight to 1 closed.
    fn bend(&self, first: HandBone, count: usize) -> f32 {
        let first = first as usize;
        let points = &self.joints[first..first + count];
        let turn: f32 = points
            .windows(3)
            .map(|p| (p[1].at - p[0].at).angle_between(p[2].at - p[1].at))
            .filter(|angle| angle.is_finite())
            .sum();
        // A closed fist bends each of the thumb's two joints 45 degrees or so,
        // and a finger's three 75.
        let closed = if count == 4 { PI * 0.5 } else { PI * 1.25 };
        share(turn, closed * 0.1, closed)
    }

    /// Nothing while the joints make no hand.
    fn doing(&self, hand: Hand) -> Option<Doing> {
        use HandBone::*;
        let knuckle = self.at(MiddleProximal);
        let ahead = (knuckle - self.at(Wrist)).try_normalize()?;
        let thumbward = (self.at(IndexProximal) - self.at(LittleProximal)).try_normalize()?;
        // Out of the palm: for the right hand thumb, fingers, palm go round one
        // way, and for the left the other.
        let side = if hand == Hand::Right { 1.0 } else { -1.0 };
        let out = (thumbward.cross(ahead) * side).try_normalize()?;
        // A controller's -Z runs from the little finger to the thumb, and its
        // Y towards the wrist.
        let y = -ahead;
        let z = -(thumbward - ahead * thumbward.dot(ahead)).try_normalize()?;
        let turn = Quat::from_mat3(&Mat3::from_cols(y.cross(z), y, z));
        let palm = self.at(MiddleMetacarpal).lerp(knuckle, 0.65);
        let fingers = [
            self.bend(ThumbMetacarpal, 4),
            self.bend(IndexMetacarpal, 5),
            self.bend(MiddleMetacarpal, 5),
            self.bend(RingMetacarpal, 5),
            self.bend(LittleMetacarpal, 5),
        ];
        // A hand at rest is a little curled, and grips nothing.
        let fist = share(fingers[2..].iter().sum::<f32>() / 3.0, 0.35, 0.75);
        let skin = [ThumbTip, IndexTip].map(|tip| self.joints[tip as usize].radius);
        let gap = self.at(ThumbTip).distance(self.at(IndexTip)) - skin[0] - skin[1];
        let pinch = share(gap, 0.03, 0.005);
        Some(Doing {
            grip: Transform::from_translation(palm + out * 0.03).with_rotation(turn),
            fingers,
            fist,
            pinch,
        })
    }

    /// Where a hand points when the headset doesn't say: from the shoulder
    /// through the knuckles, which a pinch doesn't move.
    fn points(&self, hand: Hand, head: &Transform) -> Transform {
        let from = self
            .at(HandBone::IndexProximal)
            .lerp(self.at(HandBone::ThumbProximal), 0.3);
        let side = if hand == Hand::Right { 0.17 } else { -0.17 };
        let shoulder = super::level(head) * Vec3::new(side, -0.2, 0.08);
        Transform::from_translation(from).looking_to(from - shoulder, Vec3::Y)
    }
}

/// How a hand around a controller must be, from what the controller feels.
fn around(held: &Held) -> [f32; 5] {
    let grip = held.squeeze;
    [grip, held.trigger, grip, grip, grip]
}

/// Has bare hands do what controllers do, and tells the player's hands what
/// either is doing.
pub fn settle(
    bare: Res<Bare>,
    mut player: ResMut<PlayerSpace>,
    mut feel: ResMut<Feel>,
    mut habits: Local<[Habit; 2]>,
) {
    let head = player.head;
    for hand in Hand::BOTH {
        let held = &mut feel.0[hand.index()];
        let habit = &mut habits[hand.index()];
        let pose = player.hand_mut(hand);
        pose.bare = false;
        if held.on {
            habit.bare = false;
        } else if let Some((seen, doing)) =
            bare.0[hand.index()].and_then(|seen| Some((seen, seen.doing(hand)?)))
        {
            habit.bare = true;
            *held = Held {
                on: true,
                trigger: habit.pull(&doing),
                squeeze: doing.fist,
                ..default()
            };
            pose.bare = true;
            pose.tracked = true;
            pose.grip = doing.grip;
            pose.aim = seen.aim.unwrap_or_else(|| seen.points(hand, &head));
            pose.fingers = doing.fingers;
        } else if habit.bare {
            // Out of the cameras' sight for a moment, and still doing what it
            // was, like a controller that is.
            *held = Held {
                on: true,
                trigger: pose.trigger,
                squeeze: pose.squeeze,
                ..default()
            };
        }
        if !habit.bare {
            pose.fingers = around(held);
        }
        (pose.trigger, pose.squeeze) = (held.trigger, held.squeeze);
    }
}

/// A piece of the plain hand drawn where the player's own is, until a game
/// draws its own: a joint, or the bone from the joint before it.
#[derive(Component, Clone, Copy)]
pub(super) enum Piece {
    Joint(Hand, usize),
    Bone(Hand, usize, usize),
}

/// The joint a finger's joint hangs off.
fn before(joint: usize) -> usize {
    use HandBone::*;
    let firsts = [
        ThumbMetacarpal,
        IndexMetacarpal,
        MiddleMetacarpal,
        RingMetacarpal,
        LittleMetacarpal,
    ];
    if firsts.iter().any(|first| *first as usize == joint) {
        Wrist as usize
    } else {
        joint - 1
    }
}

pub(super) fn spawn(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let ball = meshes.add(Sphere::new(1.0).mesh().ico(3).expect("a small sphere"));
    let rod = meshes.add(Cylinder::new(1.0, 1.0));
    let paint = materials.add(StandardMaterial {
        base_color: Color::srgb(0.78, 0.8, 0.84),
        perceptual_roughness: 0.7,
        ..default()
    });
    for hand in Hand::BOTH {
        for joint in HandBone::Wrist as usize..JOINTS {
            let mut piece = |piece, mesh: &Handle<Mesh>| {
                commands.spawn((
                    piece,
                    XrTracker,
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(paint.clone()),
                    Visibility::Hidden,
                    NotShadowCaster,
                ));
            };
            piece(Piece::Joint(hand, joint), &ball);
            if joint > HandBone::Wrist as usize {
                piece(Piece::Bone(hand, before(joint), joint), &rod);
            }
        }
    }
}

/// Draws the hands the headset sees.
pub(super) fn draw(
    engine: NonSend<Engine>,
    own: Res<OwnSeat>,
    bare: Res<Bare>,
    player: Option<Res<PlayerSpace>>,
    mut pieces: Query<(&Piece, &mut Transform, &mut Visibility)>,
) {
    let seen = Hand::BOTH.map(|hand| {
        let seen = bare.0[hand.index()]?;
        let dressed = || {
            engine.running
                && worn(&engine)
                    .any(|worn| worn.spec.player == own.0 && worn.spec.part.hand() == Some(hand))
        };
        let there = player.as_ref().is_some_and(|p| p.hand(hand).bare);
        (there && !dressed()).then_some(seen)
    });
    for (piece, mut at, mut visibility) in &mut pieces {
        let (Piece::Joint(hand, _) | Piece::Bone(hand, ..)) = *piece;
        let Some(seen) = seen[hand.index()] else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        visibility.set_if_neq(Visibility::Inherited);
        *at = match *piece {
            Piece::Joint(_, joint) => {
                let joint = seen.joints[joint];
                Transform::from_translation(joint.at).with_scale(Vec3::splat(joint.radius))
            }
            Piece::Bone(_, from, to) => {
                let (from, to) = (seen.joints[from], seen.joints[to]);
                let along = to.at - from.at;
                let turn = along
                    .try_normalize()
                    .map_or(Quat::IDENTITY, |way| Quat::from_rotation_arc(Vec3::Y, way));
                let thick = from.radius.min(to.radius);
                Transform {
                    translation: from.at.midpoint(to.at),
                    rotation: turn,
                    scale: Vec3::new(thick, along.length(), thick),
                }
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hand held out ahead at chest height, palm down, with each finger bent
    /// from 0 to 1. The left is the right's mirror image.
    pub(crate) fn held_out(hand: Hand, bends: [f32; 5]) -> Seen {
        let mut joints = [Joint {
            at: Vec3::ZERO,
            radius: 0.008,
        }; JOINTS];
        joints[HandBone::Wrist as usize].at = Vec3::ZERO;
        // Each finger from the wrist: how far over, and its bones' lengths.
        let fingers: [(f32, &[f32]); 5] = [
            (-0.03, &[0.04, 0.035, 0.03]),
            (-0.03, &[0.09, 0.04, 0.025, 0.02]),
            (-0.01, &[0.09, 0.045, 0.03, 0.02]),
            (0.01, &[0.085, 0.04, 0.03, 0.02]),
            (0.03, &[0.08, 0.03, 0.02, 0.02]),
        ];
        let mut index = HandBone::ThumbMetacarpal as usize;
        for (finger, (over, bones)) in fingers.into_iter().enumerate() {
            let mut at = Vec3::new(over, 0.0, -0.02);
            let mut way = if finger == 0 {
                Vec3::new(-0.7, 0.0, -0.7)
            } else {
                Vec3::NEG_Z
            };
            joints[index].at = at;
            // The thumb folds over the palm and the rest into it.
            let (axis, most) = if finger == 0 {
                (Vec3::NEG_Y, 0.25)
            } else {
                (Vec3::NEG_X, 1.25 / 3.0)
            };
            for (bone, length) in bones.iter().enumerate() {
                if bone > 0 {
                    way = Quat::from_axis_angle(axis, bends[finger] * most * PI) * way;
                }
                at += way * length;
                joints[index + bone + 1].at = at;
            }
            index += bones.len() + 1;
        }
        let middle = Vec3::new(0.2, 1.2, -0.4);
        for joint in &mut joints {
            joint.at += middle;
            if hand == Hand::Left {
                joint.at.x = -joint.at.x;
            }
        }
        Seen { joints, aim: None }
    }

    #[test]
    fn a_fist_grips_and_a_flat_hand_does_not() {
        for hand in Hand::BOTH {
            let flat = held_out(hand, [0.0; 5]).doing(hand).unwrap();
            assert!(flat.fist < 0.01 && flat.pinch < 0.01, "{flat:?}");
            let resting = held_out(hand, [0.2; 5]).doing(hand).unwrap();
            assert!(resting.fist < 0.01, "{resting:?}");
            let fist = held_out(hand, [1.0; 5]).doing(hand).unwrap();
            assert!(fist.fist > 0.99, "{fist:?}");
            // Around a handle, which keeps the fingers from closing.
            let handle = held_out(hand, [0.8; 5]).doing(hand).unwrap();
            assert!(handle.fist > 0.75, "{handle:?}");
        }
    }

    #[test]
    fn only_a_finger_that_was_off_the_trigger_pulls_it() {
        let hand = Hand::Right;
        let mut habit = Habit::default();
        let mut pull = |index: f32| {
            let seen = held_out(hand, [1.0, index, 1.0, 1.0, 1.0]);
            habit.pull(&seen.doing(hand).unwrap())
        };
        // A fist around something is not a shot.
        assert_eq!(pull(1.0), 0.0);
        assert_eq!(pull(0.1), 0.0);
        assert!(pull(0.9) > 0.99);
        assert_eq!(pull(0.1), 0.0);
    }

    #[test]
    fn a_pinch_pulls_the_trigger_and_grips_nothing() {
        for hand in Hand::BOTH {
            let mut seen = held_out(hand, [0.2; 5]);
            seen.joints[HandBone::ThumbTip as usize].at =
                seen.at(HandBone::IndexTip) + Vec3::Y * 0.018;
            let doing = seen.doing(hand).unwrap();
            assert!(doing.pinch > 0.99 && doing.fist < 0.01, "{doing:?}");
            assert!(Habit::default().pull(&doing) > 0.99);
        }
    }

    #[test]
    fn a_hand_is_held_like_the_controller_that_would_be_in_it() {
        for hand in Hand::BOTH {
            let grip = held_out(hand, [0.0; 5]).doing(hand).unwrap().grip;
            // Palm down, the thumbs point at each other.
            let inward = if hand == Hand::Right {
                Vec3::NEG_X
            } else {
                Vec3::X
            };
            assert!(grip.forward().abs_diff_eq(inward, 0.2), "{grip:?}");
            assert!(grip.up().abs_diff_eq(Vec3::Z, 0.2), "{grip:?}");
            // In the hollow of the palm, which faces the floor.
            assert!(grip.translation.y < 1.18 && grip.translation.y > 1.15);
        }
    }

    #[test]
    fn a_hand_points_away_from_the_shoulder() {
        let head = Transform::from_xyz(0.0, 1.6, 0.0);
        let aim = held_out(Hand::Right, [0.0; 5]).points(Hand::Right, &head);
        assert!(aim.forward().z < -0.8 && aim.forward().y < 0.0, "{aim:?}");
    }

    #[test]
    fn joints_all_in_one_place_are_no_hand() {
        let seen = Seen {
            joints: [Joint::default(); JOINTS],
            aim: None,
        };
        assert_eq!(seen.doing(Hand::Left), None);
    }

    fn world() -> App {
        let mut app = App::new();
        app.init_resource::<Bare>()
            .init_resource::<Feel>()
            .init_resource::<PlayerSpace>()
            .add_systems(Update, settle);
        app
    }

    #[test]
    fn a_controller_picked_up_again_takes_over() {
        let mut app = world();
        let right = Hand::Right.index();
        let bare = |app: &mut App, seen| app.world_mut().resource_mut::<Bare>().0[right] = seen;
        let feel = |app: &mut App, held| app.world_mut().resource_mut::<Feel>().0[right] = held;
        let pose = |app: &App| *app.world().resource::<PlayerSpace>().hand(Hand::Right);

        bare(&mut app, Some(held_out(Hand::Right, [1.0; 5])));
        app.update();
        assert!(pose(&app).bare && pose(&app).tracked && pose(&app).squeeze > 0.99);

        // A hand behind the back is still the hand that held on.
        bare(&mut app, None);
        feel(&mut app, Held::default());
        app.update();
        assert!(!pose(&app).bare && pose(&app).squeeze > 0.99);
        assert!(app.world().resource::<Feel>().0[right].on);

        // Headsets see the hand around a controller too.
        bare(&mut app, Some(held_out(Hand::Right, [1.0; 5])));
        let held = Held {
            on: true,
            trigger: 0.6,
            ..default()
        };
        feel(&mut app, held);
        app.update();
        let now = pose(&app);
        assert!(!now.bare && now.squeeze == 0.0 && now.trigger == 0.6);
        assert_eq!(now.fingers, [0.0, 0.6, 0.0, 0.0, 0.0]);
    }
}
