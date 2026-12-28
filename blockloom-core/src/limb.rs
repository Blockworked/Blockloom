//! A hand on something: where its palm is, how its arm bends to put it
//! there, and where on a thing it takes hold. The body's frame has -Z ahead,
//! +X to its right and +Y up.

use crate::grab::{GrabbableSpec, Hand, Pose};
use crate::scene::Visual;
use glam::{Mat3, Quat, Vec3};
use std::cell::RefCell;

/// A chain bent less than this, as a sine, hardly says which way it bends.
const BARELY_BENT: f32 = 0.15;

/// The world deltas that bend a two-bone chain `a`-`b`-`c` (hip, knee,
/// ankle) to put `c` on `target`, keeping the knee bending the way it does:
/// the upper bone's rotation, then the lower's after it. The nearer it is to
/// having no such way, the more its middle goes toward `bend`.
pub fn two_bone(a: Vec3, b: Vec3, c: Vec3, target: Vec3, bend: Vec3) -> (Quat, Quat) {
    let (upper, lower) = (b - a, c - b);
    let (l1, l2) = (upper.length(), lower.length());
    let to = target - a;
    if l1 < 1e-5 || l2 < 1e-5 || to.length() < 1e-5 {
        return (Quat::IDENTITY, Quat::IDENTITY);
    }
    let dir = to.normalize();
    let d = to
        .length()
        .clamp((l1 - l2).abs() + 1e-4, (l1 + l2) * 0.9999);
    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();
    let across = |v: Vec3| v - dir * dir.dot(v);
    let own = across(upper / l1);
    let told = across(bend.normalize_or_zero()) * (BARELY_BENT - own.length()).max(0.0);
    let side = (own + told)
        .try_normalize()
        .unwrap_or_else(|| dir.any_orthonormal_vector());
    let knee = a + dir * (l1 * cos_a) + side * (l1 * sin_a);
    let first = Quat::from_rotation_arc(upper / l1, (knee - a) / l1);
    let lower_now = (first * lower).normalize();
    let wanted = (a + dir * d - knee).normalize();
    (first, Quat::from_rotation_arc(lower_now, wanted))
}

/// How far past its reach a shoulder-elbow-palm chain is from `target`, 0
/// when it gets there.
pub fn out_of_reach(shoulder: Vec3, elbow: Vec3, palm: Vec3, target: Vec3) -> f32 {
    let reach = shoulder.distance(elbow) + elbow.distance(palm);
    let far = shoulder.distance(target) - reach;
    if far > 1e-4 { far } else { 0.0 }
}

/// A palm sits this far from the wrist to the furthest knuckle, or this
/// share of the forearm on a hand with no fingers.
const TO_KNUCKLE: f32 = 0.75;
const OF_FOREARM: f32 = 0.35;

/// Where the middle of a hand's closed fist is in its bone's own frame, read
/// from the pose the model stands in: arms out, slanted or hanging, with the
/// thumbs ahead. Turned the way a VR grip is, -Z out of the thumb's side of
/// the fist and +Y back up the arm, so one grip suits both kinds of hand.
///
/// `elbow` and `wrist` are the bones there in the body's frame and
/// `knuckles` where the hand's own children start.
pub fn palm(elbow: Vec3, wrist: &Pose, knuckles: &[Vec3]) -> Pose {
    let up_arm = elbow - wrist.position;
    let forearm = up_arm.length();
    let y = up_arm.try_normalize().unwrap_or(Vec3::Y);
    // The thumbs are ahead, or up when the arms reach forward.
    let z = [Vec3::Z, Vec3::NEG_Y]
        .into_iter()
        .map(|back| back - y * y.dot(back))
        .find(|back| back.length() > 0.5)
        .map_or(Vec3::Z, Vec3::normalize);
    let turn = Quat::from_mat3(&Mat3::from_cols(y.cross(z), y, z));
    let fingers = knuckles
        .iter()
        .map(|k| k.distance(wrist.position))
        .filter(|d| *d > forearm * 0.05)
        .fold(0.0, f32::max);
    let out = if fingers > 0.0 {
        // A prop's bone in the hand can sit much further out than a knuckle.
        fingers.min(forearm * 0.6) * TO_KNUCKLE
    } else {
        forearm * OF_FOREARM
    };
    let at = Pose::new(wrist.position - y * out, turn);
    wrist.relative(&at)
}

/// Where a hand goes on a thing, in the thing's own frame: how it turns too
/// when the thing has a grip point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hold {
    /// The palm, and which way the fist faces.
    Grip(Pose),
    /// Only the palm.
    Touch(Vec3),
}

/// Where a hand takes hold of an actor: at its Grabbable's grip point when it
/// has one, else at the nearest place on it to `near`. `near` and the answer
/// are in the actor's own frame, unscaled; `scale` is the actor's.
pub fn hold_on(
    grabbable: Option<&GrabbableSpec>,
    visual: Option<&Visual>,
    scale: Vec3,
    near: Vec3,
) -> Hold {
    match grabbable.filter(|spec| spec.snap) {
        Some(spec) => Hold::Grip(spec.grip().inverse()),
        None => Hold::Touch(visual.map_or(Vec3::ZERO, |v| nearest_on(v, scale, near))),
    }
}

/// The nearest point on a look to `near`, on its surface when `near` is
/// inside. A model counts as its box.
fn nearest_on(visual: &Visual, scale: Vec3, near: Vec3) -> Vec3 {
    let scale = scale.abs();
    let round = |centre: Vec3, radius: f32| {
        let out = (near - centre).try_normalize().unwrap_or(Vec3::Y);
        centre + out * radius
    };
    let half = match visual {
        Visual::Sphere { radius, .. } => return round(Vec3::ZERO, radius * scale.max_element()),
        Visual::Capsule { radius, height, .. } => {
            let half = height * scale.y * 0.5;
            let on_axis = Vec3::Y * near.y.clamp(-half, half);
            return round(on_axis, radius * scale.x.max(scale.z));
        }
        Visual::Cuboid { size, .. } => Vec3::from(*size) * scale * 0.5,
        Visual::Plane { size, .. } => Vec3::new(size[0], 0.0, size[1]) * scale * 0.5,
        Visual::Model { scale: size, .. } => Vec3::from(*size) * scale * 0.5,
        _ => return Vec3::ZERO,
    };
    let inside = near.abs().cmple(half).all();
    if !inside {
        return near.clamp(-half, half);
    }
    // Out through the closest face.
    let gap = half - near.abs();
    let mut at = near;
    let axis = if gap.x <= gap.y && gap.x <= gap.z {
        0
    } else if gap.y <= gap.z {
        1
    } else {
        2
    };
    at[axis] = half[axis].copysign(near[axis]);
    at
}

/// Where a hand would rest on something beside or before the body: a little
/// ahead of its shoulder and at a comfortable bend. It picks the place on a
/// thing with no grip point, so an arm that swings doesn't slide the hand.
pub fn resting_place(shoulder: Vec3, reach: f32) -> Vec3 {
    shoulder + Vec3::new(0.0, -0.55, -0.45) * reach
}

/// Which way an arm bends when it is straight: the elbow goes down, back and
/// out to its own side.
pub fn elbow_way(hand: Hand) -> Vec3 {
    let side = match hand {
        Hand::Left => -0.3,
        Hand::Right => 0.3,
    };
    Vec3::new(side, -1.0, 0.5)
}

/// What one character's hand holds, as the simulation has it this tick.
#[derive(Debug, Clone, PartialEq)]
pub struct InHand {
    pub actor: String,
    pub hand: Hand,
    pub target: String,
    /// How far the arm falls short of it, in metres.
    pub gap: f32,
}

thread_local! {
    // The authority sets it each tick and the reporters read it, on the
    // simulation's own thread.
    static IN_HANDS: RefCell<Vec<InHand>> = const { RefCell::new(Vec::new()) };
}

/// Notes what every character's hands hold now.
pub fn publish(now: Vec<InHand>) {
    IN_HANDS.with(|slot| *slot.borrow_mut() = now);
}

/// What `actor`'s hand holds, if anything.
pub fn in_hand(actor: &str, hand: Hand) -> Option<InHand> {
    IN_HANDS.with(|slot| {
        let slot = slot.borrow();
        slot.iter()
            .find(|held| held.hand == hand && held.actor == actor)
            .cloned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: Vec3, b: Vec3) -> bool {
        a.abs_diff_eq(b, 1e-3)
    }

    fn solve(a: Vec3, b: Vec3, c: Vec3, target: Vec3, bend: Vec3) -> (Vec3, Vec3) {
        let (first, second) = two_bone(a, b, c, target, bend);
        let knee = a + first * (b - a);
        (knee, knee + second * (first * (c - b)))
    }

    #[test]
    fn two_bones_reach_a_target_and_keep_their_bend() {
        let (a, b, c) = (Vec3::Y, Vec3::new(0.0, 0.5, -0.05), Vec3::ZERO);
        let target = Vec3::new(0.0, 0.2, 0.0);
        let (knee, ankle) = solve(a, b, c, target, Vec3::Z);
        assert!(near(ankle, target), "ankle at {ankle}");
        assert!(((knee - a).length() - (b - a).length()).abs() < 1e-4);
        assert!(knee.z < b.z, "the knee still bends forward: {knee}");
        // Out of reach, the leg straightens toward it.
        let (_, ankle) = solve(a, b, c, Vec3::new(0.0, -5.0, 0.0), Vec3::Z);
        assert!(ankle.x.abs() < 1e-3 && ankle.y < 0.0);
    }

    #[test]
    fn a_straight_arm_bends_the_way_it_is_told() {
        let (a, b, c) = (Vec3::ZERO, Vec3::NEG_Y * 0.3, Vec3::NEG_Y * 0.6);
        let target = Vec3::NEG_Y * 0.4;
        let (elbow, palm) = solve(a, b, c, target, Vec3::new(0.0, -1.0, 0.5));
        assert!(near(palm, target), "{palm}");
        assert!(elbow.z > 0.1, "elbow back: {elbow}");
    }

    #[test]
    fn a_target_past_the_arm_is_told_by_how_much() {
        let (s, e, p) = (Vec3::ZERO, Vec3::X * 0.3, Vec3::X * 0.6);
        assert_eq!(out_of_reach(s, e, p, Vec3::Y * 0.5), 0.0);
        assert!((out_of_reach(s, e, p, Vec3::Y * 0.8) - 0.2).abs() < 1e-5);
    }

    /// Both arms out, slanted and hanging put the fist's front ahead and the
    /// palm past the wrist.
    #[test]
    fn a_fist_faces_ahead_however_the_arms_rest() {
        for (elbow, wrist) in [
            (Vec3::new(0.4, 1.4, 0.0), Vec3::new(0.65, 1.4, 0.0)),
            (Vec3::new(0.35, 1.2, 0.0), Vec3::new(0.5, 1.0, 0.0)),
            (Vec3::new(0.2, 1.1, 0.0), Vec3::new(0.2, 0.85, 0.0)),
        ] {
            for side in [1.0, -1.0] {
                let mirror = Vec3::new(side, 1.0, 1.0);
                let (elbow, at) = (elbow * mirror, wrist * mirror);
                // Whatever way the bone itself is turned.
                let wrist = Pose::new(at, Quat::from_euler(glam::EulerRot::XYZ, 0.3, 1.1, -2.0));
                let palm = wrist.then(&palm(elbow, &wrist, &[]));
                assert!(near(palm.rotation * Vec3::NEG_Z, Vec3::NEG_Z));
                let along = (at - elbow).normalize();
                assert!(near(palm.rotation * Vec3::NEG_Y, along));
                let forearm = at.distance(elbow);
                assert!(near(palm.position, at + along * forearm * OF_FOREARM));
            }
        }
        // A palm-down right hand: +X points into the palm, as OpenXR has it.
        let wrist = Pose::new(Vec3::new(0.65, 1.4, 0.0), Quat::IDENTITY);
        let right = palm(Vec3::new(0.4, 1.4, 0.0), &wrist, &[]);
        assert!(near(right.rotation * Vec3::X, Vec3::Y));
        // Fingers say how long the hand is.
        let knuckle = Vec3::new(0.75, 1.4, 0.0);
        let long = palm(Vec3::new(0.4, 1.4, 0.0), &wrist, &[knuckle]);
        assert!(near(long.position, Vec3::X * 0.075));
    }

    #[test]
    fn a_hand_takes_the_grip_point_or_the_nearest_place() {
        let rail = Visual::Cuboid {
            color: String::new(),
            size: [4.0, 0.1, 0.1],
        };
        let at = |x: f32| hold_on(None, Some(&rail), Vec3::ONE, Vec3::new(x, 1.0, 0.0));
        assert_eq!(at(0.5), Hold::Touch(Vec3::new(0.5, 0.05, 0.0)));
        assert_eq!(at(9.0), Hold::Touch(Vec3::new(2.0, 0.05, 0.0)));
        // From inside, the way out is the closest face.
        let inside = hold_on(None, Some(&rail), Vec3::ONE, Vec3::new(0.5, 0.0, -0.04));
        assert_eq!(inside, Hold::Touch(Vec3::new(0.5, 0.0, -0.05)));
        let grip = GrabbableSpec {
            snap: true,
            grip_position: [0.0, -0.2, 0.0],
            grip_rotation: [0.0, 90.0, 0.0],
            ..Default::default()
        };
        let Hold::Grip(pose) = hold_on(Some(&grip), Some(&rail), Vec3::ONE, Vec3::X) else {
            panic!("a grip point");
        };
        assert!(near(pose.position, Vec3::new(0.0, -0.2, 0.0)));
        assert!(near(pose.rotation * Vec3::NEG_Z, Vec3::NEG_X));
        let ball = Visual::Sphere {
            color: String::new(),
            radius: 0.5,
        };
        let on = hold_on(None, Some(&ball), Vec3::splat(2.0), Vec3::X * 3.0);
        assert_eq!(on, Hold::Touch(Vec3::X));
    }
}
