//! The archer's stance, built from where the body is and what it aims at
//! rather than played from a clip. The host turns the body side-on to the
//! target, reads the shoulders and face off the posed skeleton, and bends
//! each arm to the hand targets here: the bow hand straight out on the line
//! from the face to the target, the draw hand pulled back along that line to
//! the corner of the mouth, each elbow pointed the way an archer's goes.

pub use glam::{Quat, Vec3};

/// Where the archer is, read off the skeleton after the body turned.
#[derive(Debug, Clone, Copy)]
pub struct BowFrame {
    pub up: Vec3,
    pub bow_shoulder: Vec3,
    pub draw_shoulder: Vec3,
    /// Where the string comes back to: the corner of the mouth.
    pub anchor: Vec3,
    /// The bow arm from shoulder to wrist with the elbow straight.
    pub reach: f32,
    pub target: Vec3,
}

/// Where each hand goes, which way each elbow points, and where the bow and
/// the string's middle are.
#[derive(Debug, Clone, Copy)]
pub struct BowPose {
    /// From the anchor toward the target, unit length.
    pub aim: Vec3,
    pub bow_wrist: Vec3,
    pub bow_elbow: Vec3,
    pub draw_wrist: Vec3,
    pub draw_elbow: Vec3,
    /// The bow's grip, on the aiming line.
    pub grip: Vec3,
    /// The string's middle, where the arrow's tail sits.
    pub nock: Vec3,
}

/// How straight the bow arm is held, as a share of its reach.
const STRAIGHT: f32 = 0.97;
/// From the wrist to the middle of the palm, in metres.
const PALM: f32 = 0.07;
/// From the drawing fingers back to the wrist, in metres.
const FINGERS: f32 = 0.07;
/// How long the draw hand takes to fly back after the release, in seconds.
const FOLLOW_THROUGH: f32 = 0.12;
/// How far it flies back past the anchor, in metres.
const FLY_BACK: f32 = 0.12;

/// Smoothstep: no jerk at either end.
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The stance for `frame`, the string `draw` of the way back (0 at rest, 1
/// at the anchor), or let go `released` seconds ago. `brace` is how far the
/// string stands behind the grip at rest.
pub fn bow_pose(frame: &BowFrame, draw: f32, released: Option<f32>, brace: f32) -> BowPose {
    let up = frame.up.try_normalize().unwrap_or(Vec3::Y);
    let aim = (frame.target - frame.anchor)
        .try_normalize()
        .unwrap_or_else(|| (frame.bow_shoulder - frame.draw_shoulder).normalize_or(Vec3::NEG_Z));
    // The grip on the aiming line, where the straight bow arm reaches it:
    // |anchor + aim t - shoulder| = arm.
    let arm = frame.reach * STRAIGHT + PALM;
    let from = frame.anchor - frame.bow_shoulder;
    let along = from.dot(aim);
    let disc = along * along - (from.length_squared() - arm * arm);
    let t = if disc >= 0.0 {
        -along + disc.sqrt()
    } else {
        // Out of reach of the line: as near as the arm comes.
        (-along).max(0.3)
    };
    let grip = frame.anchor + aim * t;
    let arm_dir = (grip - frame.bow_shoulder).normalize_or(aim);
    let bow_wrist = grip - arm_dir * PALM;
    // Which side of the aiming line the draw arm is on.
    let side = aim.cross(up).normalize_or(Vec3::X);
    let side = if (frame.draw_shoulder - frame.anchor).dot(side) >= 0.0 {
        side
    } else {
        -side
    };
    let rest = grip - aim * brace;
    let nock = match released {
        Some(_) => rest,
        None => rest.lerp(frame.anchor, ease(draw)),
    };
    let fingers = match released {
        Some(seconds) => frame.anchor - aim * (FLY_BACK * ease(seconds / FOLLOW_THROUGH)),
        None => nock,
    };
    let draw_wrist = fingers - aim * FINGERS + side * 0.02 - up * 0.02;
    BowPose {
        aim,
        bow_wrist,
        // The bow elbow turns down and away from the string.
        bow_elbow: (-up - side * 0.4).normalize(),
        draw_wrist,
        // The draw elbow points back along the line, a little up and out.
        draw_elbow: (-aim + up * 0.15 + side * 0.35).normalize(),
        grip,
        nock,
    }
}

/// The yaw about `up` that turns the line from the draw shoulder to the bow
/// shoulder toward `target`, so the bow side leads: how far an archer turns
/// side-on.
pub fn side_on_turn(up: Vec3, bow_shoulder: Vec3, draw_shoulder: Vec3, target: Vec3) -> f32 {
    let flat = |v: Vec3| v - up * v.dot(up);
    let middle = (bow_shoulder + draw_shoulder) / 2.0;
    let (Some(line), Some(to)) = (
        flat(bow_shoulder - draw_shoulder).try_normalize(),
        flat(target - middle).try_normalize(),
    ) else {
        return 0.0;
    };
    let angle = line.angle_between(to);
    if line.cross(to).dot(up) >= 0.0 {
        angle
    } else {
        -angle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An archer already side-on, aiming down +X with the bow shoulder
    /// leading: the left shoulder at +X, the face just behind it.
    fn frame(target: Vec3) -> BowFrame {
        BowFrame {
            up: Vec3::Y,
            bow_shoulder: Vec3::new(0.18, 1.45, 0.0),
            draw_shoulder: Vec3::new(-0.18, 1.45, 0.0),
            anchor: Vec3::new(0.05, 1.55, 0.08),
            reach: 0.55,
            target,
        }
    }

    #[test]
    fn the_bow_hand_holds_the_grip_on_the_line_to_the_target_at_arms_length() {
        let frame = frame(Vec3::new(15.0, 1.5, 0.0));
        let pose = bow_pose(&frame, 0.0, None, 0.14);
        let to_grip = pose.grip - frame.anchor;
        assert!(to_grip.normalize().dot(pose.aim) > 0.9999);
        let arm = (pose.grip - frame.bow_shoulder).length();
        assert!((arm - (0.55 * STRAIGHT + PALM)).abs() < 1e-4, "{arm}");
        // At rest the string stands a brace behind the grip.
        assert!((pose.nock - (pose.grip - pose.aim * 0.14)).length() < 1e-5);
    }

    #[test]
    fn drawing_brings_the_string_to_the_face_and_letting_go_snaps_it_back() {
        let frame = frame(Vec3::new(15.0, 3.0, 2.0));
        let half = bow_pose(&frame, 0.5, None, 0.14);
        let full = bow_pose(&frame, 1.0, None, 0.14);
        assert!(full.nock.distance(frame.anchor) < 1e-5);
        let rest = full.grip - full.aim * 0.14;
        assert!(half.nock.distance(rest) > 0.0 && half.nock.distance(frame.anchor) > 0.0);
        // The draw hand is behind its fingers on the string.
        assert!((full.nock - full.draw_wrist).dot(full.aim) > 0.0);
        let after = bow_pose(&frame, 1.0, Some(1.0), 0.14);
        assert!(after.nock.distance(rest) < 1e-5);
        // The draw hand follows through, back past the anchor.
        assert!((frame.anchor - after.draw_wrist).dot(after.aim) > FLY_BACK);
        // Elbows: the draw elbow points away from the target, the bow
        // elbow down.
        assert!(full.draw_elbow.dot(full.aim) < -0.5);
        assert!(full.bow_elbow.dot(Vec3::Y) < -0.5);
    }

    #[test]
    fn the_turn_brings_the_bow_shoulder_round_to_lead() {
        // Facing -Z with the left (bow) shoulder at -X and the target ahead.
        let up = Vec3::Y;
        let (bow, draw) = (Vec3::new(-0.18, 1.45, 0.0), Vec3::new(0.18, 1.45, 0.0));
        let target = Vec3::new(0.0, 1.45, -10.0);
        let turn = side_on_turn(up, bow, draw, target);
        // Facing the target square on, a quarter turn clockwise seen from
        // above brings the bow shoulder round to lead.
        assert!((turn + std::f32::consts::FRAC_PI_2).abs() < 1e-4, "{turn}");
        let turned = Quat::from_axis_angle(up, turn);
        let line = turned * (bow - draw);
        assert!(line.normalize().dot(Vec3::NEG_Z) > 0.9999);
    }
}
