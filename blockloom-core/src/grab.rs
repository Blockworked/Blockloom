//! Picking actors up in VR. A `Grabbable` actor says how it sits in a hand;
//! the runtime's `grab` system decides who holds what on the fixed tick and
//! drives the held actor there with the maths below.

use blockloom_schema_derive::Schema;
pub use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::VecDeque;

/// One of the headset player's two hands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum Hand {
    Left,
    #[default]
    Right,
}

impl Hand {
    pub const BOTH: [Hand; 2] = [Hand::Left, Hand::Right];

    pub fn other(self) -> Hand {
        match self {
            Hand::Left => Hand::Right,
            Hand::Right => Hand::Left,
        }
    }

    pub fn index(self) -> usize {
        match self {
            Hand::Left => 0,
            Hand::Right => 1,
        }
    }

    /// The words blocks use: `left hand`, `right hand`.
    pub fn name(self) -> &'static str {
        match self {
            Hand::Left => "left hand",
            Hand::Right => "right hand",
        }
    }

    /// `left hand`, `left` or `l` in any case; anything else is the right.
    pub fn parse(word: &str) -> Hand {
        let word = word.trim().to_ascii_lowercase();
        if word.starts_with('l') {
            Hand::Left
        } else {
            Hand::Right
        }
    }
}

/// What happened to a grabbable actor, as `when I'm grabbed` hears it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum GrabPhase {
    #[default]
    Grabbed,
    Released,
}

impl GrabPhase {
    pub fn name(self) -> &'static str {
        match self {
            GrabPhase::Grabbed => "grabbed",
            GrabPhase::Released => "let go",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "grabbed" => Some(GrabPhase::Grabbed),
            "let go" | "released" => Some(GrabPhase::Released),
            _ => None,
        }
    }
}

/// How a held actor follows the hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum HoldMode {
    /// Pulled to the hand by its velocity, so it still collides: a wall stops
    /// it and a heavy one lags. An actor without a dynamic body follows exactly.
    #[default]
    Physics,
    /// Follows the hand exactly and pushes whatever is in its way.
    Exact,
}

/// Lets a VR hand pick the actor up with its grip and throw it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct GrabbableSpec {
    /// Whether a hand can pick it up right now.
    pub enabled: bool,
    #[schema(label = "Follows")]
    pub hold: HoldMode,
    /// How close the hand has to come to its surface.
    #[schema(unit = "m", min = 0, max = 2, step = 0.01)]
    pub reach: f32,
    /// Sit in the hand at the grip point instead of where the hand closed on
    /// it: tools, handles, guns.
    pub snap: bool,
    /// The point the hand holds, in the actor's own frame.
    #[schema(label = "Grip at", unit = "m", show_if = "snap")]
    pub grip_position: [f32; 3],
    /// How it turns in the hand. At 0 its -Z points out of the front of the
    /// fist, the way a held sword does.
    #[schema(label = "Grip turn", unit = "°", show_if = "snap")]
    pub grip_rotation: [f32; 3],
    /// How much of the hand's speed it leaves with: 1 is as fast as the hand.
    #[schema(min = 0, max = 5, step = 0.1)]
    pub throw: f32,
}

impl Default for GrabbableSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            hold: HoldMode::Physics,
            reach: 0.08,
            snap: false,
            grip_position: [0.0; 3],
            grip_rotation: [0.0; 3],
            throw: 1.0,
        }
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

impl GrabbableSpec {
    pub fn normalize(&mut self) {
        self.reach = finite(self.reach, 0.08).clamp(0.0, 2.0);
        self.throw = finite(self.throw, 1.0).clamp(0.0, 5.0);
        for v in self.grip_position.iter_mut().chain(&mut self.grip_rotation) {
            *v = finite(*v, 0.0);
        }
    }

    /// Where the actor sits in the hand's grip frame when it snaps.
    pub fn grip(&self) -> Pose {
        let turn = turned(self.grip_rotation);
        // The grip point sits at the hand: the actor is the grip undone.
        let inverse = turn.inverse();
        Pose {
            position: inverse * -Vec3::from(self.grip_position),
            rotation: inverse,
        }
    }
}

/// Wears an actor on one of the player's hands: a glove, a claw, a
/// controller. It takes the place of the plain controller, shows only while
/// the headset sees that hand, and is an ordinary actor in everything else,
/// so blocks can curl its fingers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct VrHandSpec {
    /// Whether the hand wears it right now.
    pub enabled: bool,
    pub hand: Hand,
    /// Where it sits in the hand, from the middle of the closed fist: X to
    /// the right, -Z out of the front of the fist.
    #[schema(label = "Sits at", unit = "m", step = 0.01)]
    pub position: [f32; 3],
    /// How it turns in the hand.
    #[schema(label = "Turned", unit = "°")]
    pub rotation: [f32; 3],
}

impl Default for VrHandSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            hand: Hand::Right,
            position: [0.0; 3],
            rotation: [0.0; 3],
        }
    }
}

impl VrHandSpec {
    pub fn normalize(&mut self) {
        for v in self.position.iter_mut().chain(&mut self.rotation) {
            *v = finite(*v, 0.0);
        }
    }

    /// Where the actor sits in the hand's grip frame.
    pub fn grip(&self) -> Pose {
        Pose::new(Vec3::from(self.position), turned(self.rotation))
    }
}

fn turned(degrees: [f32; 3]) -> Quat {
    let [x, y, z] = degrees.map(f32::to_radians);
    Quat::from_euler(glam::EulerRot::YXZ, y, x, z)
}

/// A rigid pose: where and which way. No scale, since hands have none.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Pose {
    pub const IDENTITY: Pose = Pose {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
    };

    pub fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }

    /// `other` in this pose's frame, put into the world.
    pub fn then(&self, other: &Pose) -> Pose {
        Pose {
            position: self.position + self.rotation * other.position,
            rotation: (self.rotation * other.rotation).normalize(),
        }
    }

    pub fn inverse(&self) -> Pose {
        let rotation = self.rotation.inverse();
        Pose {
            position: rotation * -self.position,
            rotation,
        }
    }

    /// Where `world` stands in this pose's frame.
    pub fn relative(&self, world: &Pose) -> Pose {
        self.inverse().then(world)
    }
}

/// The fastest a held body is pulled towards the hand, so a hand that
/// teleports with the player doesn't fling it through the floor.
pub const MAX_PULL_SPEED: f32 = 30.0;
/// The fastest it is turned, radians a second.
pub const MAX_PULL_TURN: f32 = 60.0;

/// The velocities that carry a body from `now` to `target` in one step `dt`.
pub fn pull(now: &Pose, target: &Pose, dt: f32) -> (Vec3, Vec3) {
    if dt <= 0.0 {
        return (Vec3::ZERO, Vec3::ZERO);
    }
    let linear = ((target.position - now.position) / dt).clamp_length_max(MAX_PULL_SPEED);
    let mut turn = target.rotation * now.rotation.inverse();
    // The short way round.
    if turn.w < 0.0 {
        turn = -turn;
    }
    let (axis, angle) = turn.to_axis_angle();
    let angular = if angle.is_finite() && axis.is_finite() {
        (axis * angle / dt).clamp_length_max(MAX_PULL_TURN)
    } else {
        Vec3::ZERO
    };
    (linear, angular)
}

/// How long a throw looks back over the hand's path.
pub const THROW_WINDOW: f64 = 0.1;

/// A hand's recent path, for how fast it was moving when it let go. One
/// sample per fixed tick.
#[derive(Debug, Clone, Default)]
pub struct HandPath {
    samples: VecDeque<(f64, Pose)>,
}

impl HandPath {
    pub fn push(&mut self, time: f64, pose: Pose) {
        if self.samples.back().is_some_and(|(t, _)| *t >= time) {
            return;
        }
        self.samples.push_back((time, pose));
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| time - *t > THROW_WINDOW * 2.0)
        {
            self.samples.pop_front();
        }
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// The newest sample.
    pub fn last(&self) -> Option<Pose> {
        self.samples.back().map(|(_, pose)| *pose)
    }

    /// Linear and angular velocity over the last [`THROW_WINDOW`], fitted by
    /// least squares so one jittery sample doesn't decide the throw.
    pub fn velocity(&self) -> (Vec3, Vec3) {
        let Some(&(last, _)) = self.samples.back() else {
            return (Vec3::ZERO, Vec3::ZERO);
        };
        let recent: Vec<&(f64, Pose)> = self
            .samples
            .iter()
            .filter(|(t, _)| last - *t <= THROW_WINDOW + 1e-6)
            .collect();
        if recent.len() < 2 {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        let mean_t = recent.iter().map(|(t, _)| *t).sum::<f64>() / recent.len() as f64;
        let mean_p = recent.iter().map(|(_, p)| p.position).sum::<Vec3>() / recent.len() as f32;
        let mut top = Vec3::ZERO;
        let mut bottom = 0.0f32;
        for (t, pose) in &recent {
            let dt = (*t - mean_t) as f32;
            top += (pose.position - mean_p) * dt;
            bottom += dt * dt;
        }
        let linear = if bottom > 0.0 {
            top / bottom
        } else {
            Vec3::ZERO
        };
        // Spin from the oldest to the newest rotation in the window.
        let (first_t, first) = recent[0];
        let span = (last - first_t) as f32;
        let newest = recent[recent.len() - 1].1;
        let angular = if span > 0.0 {
            let mut turn = newest.rotation * first.rotation.inverse();
            if turn.w < 0.0 {
                turn = -turn;
            }
            let (axis, angle) = turn.to_axis_angle();
            if axis.is_finite() && angle.is_finite() {
                axis * angle / span
            } else {
                Vec3::ZERO
            }
        } else {
            Vec3::ZERO
        };
        (linear, angular)
    }
}

/// A thrown body's velocity at its own centre, from the hand's: spin about
/// the hand adds the speed of the body's arm around it.
pub fn throw_velocity(
    hand: &Pose,
    centre: Vec3,
    linear: Vec3,
    angular: Vec3,
    scale: f32,
) -> (Vec3, Vec3) {
    let arm = centre - hand.position;
    ((linear + angular.cross(arm)) * scale, angular * scale)
}

thread_local! {
    // What each hand holds, by actor id: the authority sets it each tick and
    // the reporters read it, on the simulation's own thread.
    static HELD: RefCell<[String; 2]> = const { RefCell::new([String::new(), String::new()]) };
}

/// Notes what the two hands hold now.
pub fn publish_held(left: &str, right: &str) {
    HELD.with(|held| {
        let mut held = held.borrow_mut();
        if held[0] != left {
            held[0] = left.to_owned();
        }
        if held[1] != right {
            held[1] = right.to_owned();
        }
    });
}

/// The id of what `hand` holds, empty for nothing.
pub fn held(hand: Hand) -> String {
    HELD.with(|held| held.borrow()[hand.index()].clone())
}

/// The hand holding actor `id`, if one is.
pub fn holder(id: &str) -> Option<Hand> {
    if id.is_empty() {
        return None;
    }
    HELD.with(|held| {
        let held = held.borrow();
        Hand::BOTH.into_iter().find(|hand| held[hand.index()] == id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3) -> bool {
        a.abs_diff_eq(b, 1e-4)
    }

    #[test]
    fn a_snapped_grip_point_sits_in_the_hand() {
        let spec = GrabbableSpec {
            snap: true,
            grip_position: [0.0, -0.1, 0.2],
            grip_rotation: [0.0, 90.0, 0.0],
            ..Default::default()
        };
        let hand = Pose::new(Vec3::new(1.0, 1.0, 1.0), Quat::from_rotation_x(0.3));
        let actor = hand.then(&spec.grip());
        let grip_point = actor.then(&Pose::new(Vec3::from(spec.grip_position), Quat::IDENTITY));
        assert!(close(grip_point.position, hand.position));
        // A quarter turn about y: its -Z points along the hand's -X.
        let forward = actor.rotation * Vec3::NEG_Z;
        assert!(close(forward, hand.rotation * Vec3::X));
    }

    #[test]
    fn an_unsnapped_hold_keeps_where_the_hand_closed() {
        let hand = Pose::new(Vec3::new(0.0, 1.0, 0.0), Quat::from_rotation_y(0.7));
        let actor = Pose::new(Vec3::new(0.1, 0.95, -0.2), Quat::from_rotation_z(0.2));
        let offset = hand.relative(&actor);
        let moved = Pose::new(Vec3::new(3.0, 2.0, 1.0), Quat::from_rotation_x(1.0));
        let after = moved.then(&offset);
        assert!(close(
            after.position - moved.position,
            moved.rotation * hand.rotation.inverse() * (actor.position - hand.position)
        ));
        assert!(
            hand.then(&offset)
                .rotation
                .abs_diff_eq(actor.rotation, 1e-5)
        );
    }

    #[test]
    fn a_pull_lands_on_the_target_in_one_step() {
        let now = Pose::new(Vec3::ZERO, Quat::IDENTITY);
        let target = Pose::new(Vec3::new(0.1, 0.0, 0.0), Quat::from_rotation_y(0.2));
        let (linear, angular) = pull(&now, &target, 1.0 / 60.0);
        assert!(close(linear, Vec3::new(6.0, 0.0, 0.0)));
        assert!(close(angular, Vec3::new(0.0, 12.0, 0.0)));
        // A hand far away pulls at the cap, not through walls at once.
        let (fast, _) = pull(
            &now,
            &Pose::new(Vec3::splat(50.0), Quat::IDENTITY),
            1.0 / 60.0,
        );
        assert!((fast.length() - MAX_PULL_SPEED).abs() < 1e-3);
    }

    #[test]
    fn a_pull_turns_the_short_way_round() {
        let now = Pose::new(Vec3::ZERO, Quat::from_rotation_y(3.0));
        let target = Pose::new(Vec3::ZERO, Quat::from_rotation_y(-3.0));
        let (_, angular) = pull(&now, &target, 1.0);
        assert!(angular.length() < 0.3, "{angular}");
    }

    #[test]
    fn a_throw_follows_the_hands_last_moves() {
        let mut path = HandPath::default();
        // Slow, then 4 m/s along x for the last tenth of a second.
        for i in 0..20 {
            let t = i as f64 / 60.0;
            let x = if i < 10 {
                0.0
            } else {
                (t - 10.0 / 60.0) as f32 * 4.0
            };
            path.push(t, Pose::new(Vec3::new(x, 1.0, 0.0), Quat::IDENTITY));
        }
        let (linear, angular) = path.velocity();
        assert!((linear.x - 4.0).abs() < 0.05, "{linear}");
        assert!(linear.y.abs() < 1e-4 && angular.length() < 1e-4);
    }

    #[test]
    fn a_flicked_wrist_spins_what_it_throws() {
        let mut path = HandPath::default();
        for i in 0..7 {
            let t = i as f64 / 60.0;
            path.push(
                t,
                Pose::new(Vec3::ZERO, Quat::from_rotation_x(t as f32 * 6.0)),
            );
        }
        let (_, angular) = path.velocity();
        assert!(close(angular, Vec3::new(6.0, 0.0, 0.0)), "{angular}");
        // The far end of a held stick moves faster than the wrist.
        let hand = Pose::IDENTITY;
        let (tip, _) = throw_velocity(&hand, Vec3::new(0.0, 0.0, -1.0), Vec3::ZERO, angular, 1.0);
        assert!(close(tip, Vec3::new(0.0, 6.0, 0.0)), "{tip}");
    }

    #[test]
    fn one_sample_throws_nothing() {
        let mut path = HandPath::default();
        path.push(1.0, Pose::IDENTITY);
        assert_eq!(path.velocity(), (Vec3::ZERO, Vec3::ZERO));
    }

    #[test]
    fn reporters_know_who_holds_what() {
        publish_held("a1", "");
        assert_eq!(held(Hand::Left), "a1");
        assert_eq!(holder("a1"), Some(Hand::Left));
        assert_eq!(holder(""), None);
        assert_eq!(holder("a2"), None);
        publish_held("", "");
    }

    #[test]
    fn hands_and_phases_read_as_blocks_spell_them() {
        assert_eq!(Hand::parse("Left Hand"), Hand::Left);
        assert_eq!(Hand::parse("right hand"), Hand::Right);
        assert_eq!(GrabPhase::parse("let go"), Some(GrabPhase::Released));
        assert_eq!(GrabPhase::parse("Grabbed"), Some(GrabPhase::Grabbed));
    }
}
