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
    /// A hand could pick it up now, by touch or from afar.
    InReach,
    OutOfReach,
}

impl GrabPhase {
    pub fn name(self) -> &'static str {
        match self {
            GrabPhase::Grabbed => "grabbed",
            GrabPhase::Released => "let go",
            GrabPhase::InReach => "in reach",
            GrabPhase::OutOfReach => "out of reach",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "grabbed" => Some(GrabPhase::Grabbed),
            "let go" | "released" => Some(GrabPhase::Released),
            "in reach" => Some(GrabPhase::InReach),
            "out of reach" => Some(GrabPhase::OutOfReach),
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

/// What the player's other hand does to an actor the first one holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum OtherHand {
    /// Takes it from the first.
    #[default]
    Takes,
    /// Turns it while the first keeps hold: a rifle, a bat, a broom.
    Steers,
    /// Carries it as much as the first does: a box, a wheel, a big sword.
    Shares,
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
    /// How far away a hand can point at it and squeeze to have it fly there.
    /// At 0 it takes a touch.
    #[schema(label = "Comes from", unit = "m", min = 0, max = 100, step = 0.5)]
    pub far: f32,
    pub other_hand: OtherHand,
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
            far: 0.0,
            other_hand: OtherHand::Takes,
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
        self.far = finite(self.far, 0.0).clamp(0.0, 100.0);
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

/// A part of a headset player that a game can dress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Schema)]
pub enum VrPart {
    Head,
    LeftHand,
    #[default]
    RightHand,
}

impl VrPart {
    pub const ALL: [VrPart; 3] = [VrPart::Head, VrPart::LeftHand, VrPart::RightHand];

    pub fn hand(self) -> Option<Hand> {
        match self {
            VrPart::Head => None,
            VrPart::LeftHand => Some(Hand::Left),
            VrPart::RightHand => Some(Hand::Right),
        }
    }
}

impl From<Hand> for VrPart {
    fn from(hand: Hand) -> Self {
        match hand {
            Hand::Left => VrPart::LeftHand,
            Hand::Right => VrPart::RightHand,
        }
    }
}

/// Wears an actor on a headset player's hand or head: a glove, a claw, a
/// helmet. It takes the place of the plain controller or headset, shows only
/// while they have that part in VR, and is an ordinary actor in everything
/// else, so blocks can curl its fingers. Nobody sees what is on their own
/// head.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct VrWornSpec {
    /// Whether they wear it right now.
    pub enabled: bool,
    /// Which player wears it (0 is the first).
    #[schema(min = 0, max = 16)]
    pub player: u8,
    #[schema(label = "Worn on")]
    pub part: VrPart,
    /// Where it sits: from the middle of the closed fist, with -Z out of its
    /// front, or from between the eyes, with -Z ahead.
    #[schema(label = "Sits at", unit = "m", step = 0.01)]
    pub position: [f32; 3],
    /// How it turns there.
    #[schema(label = "Turned", unit = "°")]
    pub rotation: [f32; 3],
}

impl Default for VrWornSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            player: 0,
            part: VrPart::RightHand,
            position: [0.0; 3],
            rotation: [0.0; 3],
        }
    }
}

impl VrWornSpec {
    pub fn normalize(&mut self) {
        for v in self.position.iter_mut().chain(&mut self.rotation) {
            *v = finite(*v, 0.0);
        }
    }

    /// Where the actor sits in the frame of the part that wears it.
    pub fn sits(&self) -> Pose {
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

/// Two hands this close on an actor say nothing about which way it points;
/// by the second number they decide it wholly.
const TOO_CLOSE: (f32, f32) = (0.03, 0.12);

/// Where an actor held by both of a player's hands goes. Each is where the
/// hand is and where the actor sat in it when it closed; `first` is the one
/// that had it first.
///
/// The two places they hold can only be brought onto the line between the
/// hands, since hands move apart and the actor doesn't stretch.
pub fn between_hands(how: OtherHand, first: (&Pose, &Pose), second: (&Pose, &Pose)) -> Pose {
    let one = first.0.then(first.1);
    if how == OtherHand::Takes {
        return second.0.then(second.1);
    }
    let two = second.0.then(second.1);
    // The two holds in the actor's own frame.
    let (here, there) = (first.1.inverse().position, second.1.inverse().position);
    let (rotation, held, hand) = match how {
        OtherHand::Shares => (
            one.rotation.slerp(two.rotation, 0.5),
            here.midpoint(there),
            first.0.position.midpoint(second.0.position),
        ),
        _ => (one.rotation, here, first.0.position),
    };
    let along = there - here;
    let wanted = second.0.position - first.0.position;
    let sure = (along.length().min(wanted.length()) - TOO_CLOSE.0) / (TOO_CLOSE.1 - TOO_CLOSE.0);
    let swing = match ((rotation * along).try_normalize(), wanted.try_normalize()) {
        (Some(from), Some(to)) => {
            Quat::IDENTITY.slerp(Quat::from_rotation_arc(from, to), sure.clamp(0.0, 1.0))
        }
        _ => Quat::IDENTITY,
    };
    let rotation = (swing * rotation).normalize();
    Pose::new(hand - rotation * held, rotation)
}

/// How far off its pointing line a hand still means an actor, as the sine of
/// the angle: about 12 degrees, plus the actor's own size.
const POINT_SPREAD: f32 = 0.2;

/// How well a hand at `from` pointing `along` (one long) picks out something
/// at `centre`, `size` across from its middle: lower is better, `None` when
/// it doesn't.
pub fn pointed_at(from: Vec3, along: Vec3, centre: Vec3, size: f32, far: f32) -> Option<f32> {
    let to = centre - from;
    let ahead = to.dot(along);
    if ahead <= 0.0 || ahead - size > far {
        return None;
    }
    let aside = (to - along * ahead).length();
    let off = (aside - size).max(0.0) / to.length();
    // Of two on the line, the one nearer its middle, then the nearer one.
    (off <= POINT_SPREAD).then(|| off + 0.1 * aside / to.length() + 0.001 * ahead)
}

/// How fast something called from afar comes, metres a second: slower as it
/// arrives, so it can be seen and caught.
pub fn come_speed(distance: f32) -> f32 {
    (distance * 8.0).clamp(1.5, 12.0)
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

/// Whose hand: the player's seat (0 is this machine's own) and which one.
pub type Whose = (u8, Hand);

/// What the players' hands hold and could pick up, by actor id. The hand
/// that had an actor first comes first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Holding {
    pub held: Vec<(Whose, String)>,
    pub reachable: Vec<(Whose, String)>,
}

thread_local! {
    // The authority sets it each tick and the reporters read it, on the
    // simulation's own thread.
    static HOLDING: RefCell<Holding> = RefCell::default();
}

/// Notes what the hands hold now.
pub fn publish(now: Holding) {
    HOLDING.with(|slot| *slot.borrow_mut() = now);
}

fn of(list: &[(Whose, String)], whose: Whose) -> String {
    let found = list.iter().find(|(who, _)| *who == whose);
    found.map(|(_, id)| id.clone()).unwrap_or_default()
}

/// The id of what a hand holds, empty for nothing.
pub fn held(whose: Whose) -> String {
    HOLDING.with(|slot| of(&slot.borrow().held, whose))
}

/// The id of what a hand would pick up if it closed, empty for nothing.
pub fn reachable(whose: Whose) -> String {
    HOLDING.with(|slot| of(&slot.borrow().reachable, whose))
}

/// The hand holding actor `id`, if one is: the first, of two.
pub fn holder(id: &str) -> Option<Whose> {
    HOLDING.with(|slot| {
        let slot = slot.borrow();
        let found = slot.held.iter().find(|(_, held)| held == id);
        found.map(|(whose, _)| *whose)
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
        let left = (0, Hand::Left);
        publish(Holding {
            held: vec![(left, "a1".into()), ((1, Hand::Left), "a2".into())],
            reachable: vec![((0, Hand::Right), "a3".into())],
        });
        assert_eq!(held(left), "a1");
        assert_eq!(held((1, Hand::Left)), "a2");
        assert_eq!(holder("a1"), Some(left));
        assert_eq!(holder(""), None);
        assert_eq!(reachable((0, Hand::Right)), "a3");
        assert_eq!(reachable(left), "");
        publish(Holding::default());
    }

    #[test]
    fn hands_and_phases_read_as_blocks_spell_them() {
        assert_eq!(Hand::parse("Left Hand"), Hand::Left);
        assert_eq!(Hand::parse("right hand"), Hand::Right);
        assert_eq!(GrabPhase::parse("let go"), Some(GrabPhase::Released));
        assert_eq!(GrabPhase::parse("Grabbed"), Some(GrabPhase::Grabbed));
    }

    /// A stick along z held near its end by the first hand and further along
    /// by the second, as each closed on it.
    fn stick(first: Vec3, second: Vec3) -> (Pose, Pose, Pose) {
        let actor = Pose::IDENTITY;
        let hands = [first, second].map(|at| Pose::new(at, Quat::from_rotation_y(0.4)));
        (actor, hands[0].relative(&actor), hands[1].relative(&actor))
    }

    #[test]
    fn a_second_hand_changes_nothing_until_it_moves() {
        let (a, b) = (Vec3::new(0.0, 0.0, 0.3), Vec3::new(0.0, 0.0, -0.3));
        let (actor, one, two) = stick(a, b);
        let turn = Quat::from_rotation_y(0.4);
        for how in [OtherHand::Steers, OtherHand::Shares] {
            let at = between_hands(
                how,
                (&Pose::new(a, turn), &one),
                (&Pose::new(b, turn), &two),
            );
            assert!(close(at.position, actor.position), "{how:?} {at:?}");
            assert!(at.rotation.abs_diff_eq(actor.rotation, 1e-4));
        }
    }

    #[test]
    fn a_steering_hand_points_it_and_the_first_keeps_its_hold() {
        let (a, b) = (Vec3::new(0.0, 0.0, 0.3), Vec3::new(0.0, 0.0, -0.3));
        let (_, one, two) = stick(a, b);
        let turn = Quat::from_rotation_y(0.4);
        // The second hand goes up and further off than the stick is long.
        let up = a + Vec3::new(0.0, 0.8, 0.0);
        let at = between_hands(
            OtherHand::Steers,
            (&Pose::new(a, turn), &one),
            (&Pose::new(up, turn), &two),
        );
        assert!(close(at.rotation * Vec3::NEG_Z, Vec3::Y), "{at:?}");
        assert!(close(at.then(&one.inverse()).position, a));
    }

    #[test]
    fn a_shared_box_sits_midway_between_the_hands() {
        let (a, b) = (Vec3::new(-0.3, 0.0, 0.0), Vec3::new(0.3, 0.0, 0.0));
        let (_, one, two) = stick(a, b);
        let turn = Quat::from_rotation_y(0.4);
        let lift = Vec3::new(0.0, 1.0, 0.0);
        let at = between_hands(
            OtherHand::Shares,
            (&Pose::new(a + lift, turn), &one),
            (&Pose::new(b + lift + Vec3::X * 0.2, turn), &two),
        );
        assert!(close(at.position, Vec3::new(0.1, 1.0, 0.0)), "{at:?}");
        // Hands brought together don't spin it.
        let together = between_hands(
            OtherHand::Shares,
            (&Pose::new(lift, turn), &one),
            (&Pose::new(lift + Vec3::Y * 0.01, turn), &two),
        );
        assert!(together.rotation.abs_diff_eq(Quat::IDENTITY, 1e-3));
    }

    #[test]
    fn a_hand_picks_out_what_it_points_at() {
        let from = Vec3::Y;
        let ahead = |at: Vec3| pointed_at(from, Vec3::NEG_Z, at, 0.1, 5.0);
        let on = ahead(Vec3::new(0.0, 1.0, -3.0)).unwrap();
        let beside = ahead(Vec3::new(0.4, 1.0, -3.0)).unwrap();
        assert!(on < beside);
        assert_eq!(ahead(Vec3::new(2.0, 1.0, -3.0)), None);
        assert_eq!(ahead(Vec3::new(0.0, 1.0, 3.0)), None, "behind the hand");
        assert_eq!(ahead(Vec3::new(0.0, 1.0, -6.0)), None, "too far");
    }
}
