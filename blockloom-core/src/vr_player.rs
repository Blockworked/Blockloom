//! The VrPlayer: how somebody in a headset stands in the game as this actor.
//!
//! The actor stays an ordinary player, so a desktop player and a headset one
//! can play the same actor. This only maps their room onto it: nothing here
//! moves them through the game. A game does that however it likes, with the
//! blocks and scripts that move any actor, from where the hands are; or it
//! adds `VrSticks` for the usual sticks. Everything here is pure, so the
//! simulation and the headset's client can both run it.

use crate::grab::Hand;
use crate::physics::controller::{CollisionFlags, Surface};
use blockloom_schema_derive::Schema;
pub use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;

/// Plays this actor from a VR headset: the player's own steps, leans and
/// ducks move its body. A flat game ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct VrPlayerSpec {
    pub enabled: bool,
    /// Which player's headset plays it (0 is the first), when it has no
    /// character motor to say so.
    #[schema(min = 0, max = 16)]
    pub player: u8,
    /// Play from a chair: the eyes start at the eye height instead of the
    /// player's own height over their floor.
    pub seated: bool,
    /// How far over the actor's feet a seated player's eyes are.
    #[schema(unit = "m", min = 0.2, max = 3, step = 0.05, show_if = "seated")]
    pub eye_height: f32,
    /// Darkens the edges of the view while the game moves the player, however
    /// it does, which helps against motion sickness. 0 never does.
    #[schema(unit = "%", min = 0, max = 100, step = 5)]
    pub vignette: f32,
    /// Shows the player the room they are in where the game would draw sky,
    /// on a headset that can: the scene stands in their own home.
    pub real_room: bool,
}

impl Default for VrPlayerSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            player: 0,
            seated: false,
            eye_height: 1.6,
            vignette: 50.0,
            real_room: false,
        }
    }
}

/// Which way pushing the stick forward walks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum Steer {
    /// Where the player looks.
    #[default]
    Head,
    /// Where the hand on the walking stick points, so they can look around.
    Hand,
}

/// What the turning stick does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, Schema)]
pub enum TurnMode {
    /// A step at a time, the easiest on the stomach.
    #[default]
    Snap,
    Smooth,
    /// The player turns by turning around.
    Off,
}

/// The usual VR sticks for a `VrPlayer`: walking, turning and teleporting,
/// each optional. A game that moves its players some other way leaves this
/// component out, and nothing moves them but what it does itself.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct VrSticksSpec {
    pub enabled: bool,
    /// The left stick walks the actor's Character motor, at its speeds.
    #[schema(label = "Stick walks")]
    pub walk: bool,
    #[schema(label = "Walk towards", show_if = "walk")]
    pub steer: Steer,
    /// What the right stick does sideways.
    #[schema(label = "Turning")]
    pub turn: TurnMode,
    #[schema(unit = "°", min = 5, max = 180, step = 5, show_if = "turn=Snap")]
    pub turn_angle: f32,
    #[schema(unit = "°/s", min = 10, max = 360, step = 10, show_if = "turn=Smooth")]
    pub turn_speed: f32,
    /// Pushing the right stick forward aims a jump to a spot on the ground,
    /// and letting it go makes it.
    pub teleport: bool,
    #[schema(
        label = "Teleport reach",
        unit = "m",
        min = 1,
        max = 50,
        show_if = "teleport"
    )]
    pub teleport_range: f32,
}

impl Default for VrSticksSpec {
    fn default() -> Self {
        Self {
            enabled: true,
            walk: true,
            steer: Steer::Head,
            turn: TurnMode::Snap,
            turn_angle: 30.0,
            turn_speed: 120.0,
            teleport: true,
            teleport_range: 8.0,
        }
    }
}

fn within(value: f32, low: f32, high: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        fallback
    }
}

fn on(b: bool) -> f64 {
    f64::from(u8::from(b))
}

impl VrPlayerSpec {
    pub fn normalize(&mut self) {
        let usual = Self::default();
        self.eye_height = within(self.eye_height, 0.2, 3.0, usual.eye_height);
        self.vignette = within(self.vignette, 0.0, 100.0, usual.vignette);
    }

    fn get(&self, setting: &str) -> Option<f64> {
        Some(match setting {
            "seated" => on(self.seated),
            "eye height" => f64::from(self.eye_height),
            "vignette" => f64::from(self.vignette),
            "real room" => on(self.real_room),
            _ => return None,
        })
    }

    fn set(&mut self, setting: &str, value: f64) {
        match setting {
            "seated" => self.seated = value != 0.0,
            "eye height" => self.eye_height = value as f32,
            "vignette" => self.vignette = value as f32,
            "real room" => self.real_room = value != 0.0,
            _ => return,
        }
        self.normalize();
    }
}

impl VrSticksSpec {
    pub fn normalize(&mut self) {
        let usual = Self::default();
        self.turn_angle = within(self.turn_angle, 5.0, 180.0, usual.turn_angle);
        self.turn_speed = within(self.turn_speed, 10.0, 360.0, usual.turn_speed);
        self.teleport_range = within(self.teleport_range, 1.0, 50.0, usual.teleport_range);
    }

    fn get(&self, setting: &str) -> Option<f64> {
        Some(match setting {
            "stick walking" => on(self.walk),
            "walk by hand" => on(self.steer == Steer::Hand),
            "snap turning" => on(self.turn == TurnMode::Snap),
            "smooth turning" => on(self.turn == TurnMode::Smooth),
            "turn angle" => f64::from(self.turn_angle),
            "turn speed" => f64::from(self.turn_speed),
            "stick teleport" => on(self.teleport),
            "teleport reach" => f64::from(self.teleport_range),
            _ => return None,
        })
    }

    fn set(&mut self, setting: &str, value: f64) {
        let on = value != 0.0;
        let number = value as f32;
        // Switching one kind of turning off leaves the other alone.
        let turning = |now: TurnMode, kind: TurnMode| match (on, now == kind) {
            (true, _) => kind,
            (false, true) => TurnMode::Off,
            (false, false) => now,
        };
        match setting {
            "stick walking" => self.walk = on,
            "walk by hand" => self.steer = if on { Steer::Hand } else { Steer::Head },
            "snap turning" => self.turn = turning(self.turn, TurnMode::Snap),
            "smooth turning" => self.turn = turning(self.turn, TurnMode::Smooth),
            "turn angle" => self.turn_angle = number,
            "turn speed" => self.turn_speed = number,
            "stick teleport" => self.teleport = on,
            "teleport reach" => self.teleport_range = number,
            _ => return,
        }
        self.normalize();
    }
}

/// Every setting of both components, for dropdowns.
pub const SETTINGS: &[&str] = &[
    "seated",
    "eye height",
    "vignette",
    "real room",
    "stick walking",
    "walk by hand",
    "snap turning",
    "smooth turning",
    "turn angle",
    "turn speed",
    "stick teleport",
    "teleport reach",
];

/// How a headset plays an actor: standing in it, and by the sticks if the
/// game wants them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Play {
    pub player: VrPlayerSpec,
    pub sticks: Option<VrSticksSpec>,
}

impl Play {
    fn get(&self, setting: &str) -> f64 {
        let setting = setting.trim().to_ascii_lowercase();
        self.player
            .get(&setting)
            .or_else(|| self.sticks?.get(&setting))
            .unwrap_or(0.0)
    }

    fn set(&mut self, setting: &str, value: f64) {
        let setting = setting.trim().to_ascii_lowercase();
        self.player.set(&setting, value);
        if let Some(sticks) = &mut self.sticks {
            sticks.set(&setting, value);
        }
    }
}

thread_local! {
    static SEATS: RefCell<HashMap<String, u8>> = RefCell::default();
    /// What each player chose this run, in order, by seat. It is theirs, not
    /// the actor's, so it holds through scene switches and respawns.
    static CHOSEN: RefCell<Vec<(u8, String, f64)>> = const { RefCell::new(Vec::new()) };
    /// What is in force, for reporters.
    static LIVE: RefCell<HashMap<u8, Play>> = RefCell::default();
    /// Where the teleport each is aiming comes down.
    static LANDING: RefCell<HashMap<u8, [f32; 3]>> = RefCell::default();
}

/// Forgets what the last run's players chose.
pub fn reset() {
    CHOSEN.with(|chosen| chosen.borrow_mut().clear());
    LIVE.with(|live| live.borrow_mut().clear());
    LANDING.with(|landing| landing.borrow_mut().clear());
}

/// Changes a player's setting for the rest of the run.
pub fn choose(seat: u8, setting: &str, value: f64) {
    CHOSEN.with(|chosen| {
        let mut chosen = chosen.borrow_mut();
        chosen.retain(|(who, name, _)| *who != seat || !name.eq_ignore_ascii_case(setting));
        chosen.push((seat, setting.to_owned(), value));
    });
    LIVE.with(|live| {
        if let Some(live) = live.borrow_mut().get_mut(&seat) {
            live.set(setting, value);
        }
    });
}

/// An actor's own settings with what the player chose on top, which reporters
/// then read.
pub fn chosen(seat: u8, mut play: Play) -> Play {
    CHOSEN.with(|chosen| {
        for (_, setting, value) in chosen.borrow().iter().filter(|(who, ..)| *who == seat) {
            play.set(setting, *value);
        }
    });
    LIVE.with(|live| live.borrow_mut().insert(seat, play));
    play
}

/// A player's setting in force now. A stick setting is 0 without the sticks.
pub fn setting(seat: u8, name: &str) -> f64 {
    LIVE.with(|live| live.borrow().get(&seat).copied())
        .unwrap_or_default()
        .get(name)
}

/// Notes which players' seats the actors that are theirs belong to.
pub fn publish_seats(seats: HashMap<String, u8>) {
    SEATS.with(|slot| *slot.borrow_mut() = seats);
}

/// The seat of the player whose headset an actor's blocks mean: the one it
/// plays or is worn by, else whoever holds it, else this machine's own.
pub fn seat_of(actor: &str) -> u8 {
    SEATS
        .with(|slot| slot.borrow().get(actor).copied())
        .or_else(|| crate::grab::holder(actor).map(|(seat, _)| seat))
        .unwrap_or(0)
}

pub fn publish_landing(seat: u8, at: Option<[f32; 3]>) {
    LANDING.with(|landing| match at {
        Some(at) => landing.borrow_mut().insert(seat, at),
        None => landing.borrow_mut().remove(&seat),
    });
}

/// Where the teleport a player is aiming comes down, if anywhere they can
/// stand.
pub fn landing(seat: u8) -> Option<[f32; 3]> {
    LANDING.with(|landing| landing.borrow().get(&seat).copied())
}

/// A teleport being aimed: by the stick, or by the game.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aim {
    pub hand: Hand,
    pub reach: f32,
}

/// How far a stick leans before it asks for something, and how near its rest
/// it comes back before it can ask again.
const PUSHED: f32 = 0.7;
const RESTED: f32 = 0.4;
/// Smooth turning starts past this.
const DEAD: f32 = 0.2;

/// Reads the turning stick.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Turner {
    /// This push has already turned.
    spent: bool,
}

impl Turner {
    /// How far to turn now, in radians, positive to the left.
    pub fn step(&mut self, spec: &VrSticksSpec, stick: [f32; 2], dt: f32) -> f32 {
        let [x, y] = stick;
        if x.abs() < RESTED {
            self.spent = false;
        }
        match spec.turn {
            TurnMode::Off => 0.0,
            TurnMode::Snap => {
                if self.spent || x.abs() < PUSHED || x.abs() < y.abs() {
                    return 0.0;
                }
                self.spent = true;
                -x.signum() * spec.turn_angle.to_radians()
            }
            TurnMode::Smooth => {
                let lean = ((x.abs() - DEAD) / (1.0 - DEAD)).clamp(0.0, 1.0);
                -x.signum() * lean * spec.turn_speed.to_radians() * dt
            }
        }
    }
}

/// What the teleport stick asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Teleport {
    #[default]
    Rest,
    Aim,
    /// Let go: jump to where it pointed.
    Go,
    /// Called off just now.
    Off,
}

/// Reads the teleport stick: forward aims, letting go jumps, and pulling it
/// back or aside first calls it off.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Aimer {
    aiming: bool,
    /// Called off: the stick has to rest before it aims again.
    off: bool,
}

impl Aimer {
    pub fn step(&mut self, stick: [f32; 2]) -> Teleport {
        let [x, y] = stick;
        let lean = x.hypot(y);
        if lean < RESTED {
            self.off = false;
            return if std::mem::take(&mut self.aiming) {
                Teleport::Go
            } else {
                Teleport::Rest
            };
        }
        if self.aiming && y < RESTED * 0.5 {
            self.aiming = false;
            self.off = true;
            return Teleport::Off;
        }
        if !self.aiming && !self.off && y > PUSHED && y > x.abs() {
            self.aiming = true;
        }
        if self.aiming {
            Teleport::Aim
        } else {
            Teleport::Rest
        }
    }
}

/// The curve a teleport is aimed along, and where it comes down.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arc {
    /// From the hand to where it ends.
    pub points: Vec<Vec3>,
    /// The ground it meets, if somebody can stand there.
    pub landing: Option<Vec3>,
}

const FALL: f32 = 9.81;
const ARC_STEP: f32 = 0.05;
/// Three seconds of flight, about 40 m down.
const ARC_STEPS: usize = 60;

/// Throws a curve from `from` along `along` that comes down `range` away on
/// flat ground at its best. `meet` answers the first thing between two points
/// and which way its surface faces; `fits` whether a body can stand on a spot.
pub fn arc(
    from: Vec3,
    along: Vec3,
    range: f32,
    slope_limit: f32,
    mut meet: impl FnMut(Vec3, Vec3) -> Option<(Vec3, Vec3)>,
    fits: impl FnOnce(Vec3) -> bool,
) -> Arc {
    let mut at = from;
    let mut velocity = along.normalize_or_zero() * (range * FALL).sqrt();
    let mut points = vec![at];
    for _ in 0..ARC_STEPS {
        velocity.y -= FALL * ARC_STEP;
        let next = at + velocity * ARC_STEP;
        if let Some((point, normal)) = meet(at, next) {
            points.push(point);
            let floor = CollisionFlags::classify(normal.to_array(), [0.0, 1.0, 0.0], slope_limit)
                == Surface::Floor;
            return Arc {
                points,
                landing: (floor && fits(point)).then_some(point),
            };
        }
        points.push(next);
        at = next;
    }
    Arc {
        points,
        landing: None,
    }
}

/// The top of a head over its eyes.
const CROWN: f32 = 0.12;
/// Lower than this much of their full height, the player is crouching. They
/// stand again a little above it.
const CROUCHED: f32 = 0.7;
const STOOD: f32 = 0.76;

/// A headset player's walk around their own room, as the simulation follows
/// it. `walked` is how far their head has moved over the floor since the
/// headset started, x and z, turned into the world.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Room {
    walked: Option<[f32; 2]>,
    /// How far their head is from over the body, which something is in the
    /// way of.
    lag: [f32; 2],
    /// The highest their eyes have been, which is them standing up.
    tallest: f32,
    crouched: bool,
}

impl Room {
    /// How far the body has to go to be under the head.
    pub fn follow(&mut self, walked: [f32; 2]) -> [f32; 2] {
        let before = self.walked.replace(walked).unwrap_or(walked);
        [0, 1].map(|i| self.lag[i] + walked[i] - before[i])
    }

    /// How much of it the body went.
    pub fn went(&mut self, wanted: [f32; 2], went: [f32; 2]) {
        self.lag = [0, 1].map(|i| wanted[i] - went[i]);
    }

    /// Puts the body straight under the head, wherever that is now.
    pub fn gather(&mut self) {
        self.lag = [0.0; 2];
    }

    pub fn lag(&self) -> [f32; 2] {
        self.lag
    }

    /// Where the head's walk started from, for a body standing at `body`: it
    /// only moves when the game moves the player, never when they walk.
    pub fn origin(&self, body: [f32; 2]) -> [f32; 2] {
        let walked = self.walked.unwrap_or_default();
        [0, 1].map(|i| body[i] + self.lag[i] - walked[i])
    }

    /// Notes how high the eyes are over the floor, and answers how tall the
    /// body is now. None while the headset doesn't say.
    pub fn stature(&mut self, eyes: f32) -> Option<f32> {
        if !eyes.is_finite() || eyes <= 0.1 {
            self.crouched = false;
            return None;
        }
        // Nobody's eyes are higher: a headset lifted off isn't a tall player.
        self.tallest = self.tallest.max(eyes.min(2.2));
        self.crouched = eyes < self.tallest * if self.crouched { STOOD } else { CROUCHED };
        Some(eyes + CROWN)
    }

    /// Whether the player is crouching themselves.
    pub fn crouched(&self) -> bool {
        self.crouched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snap_turn_turns_once_a_push_and_a_forward_push_never_turns() {
        let spec = VrSticksSpec::default();
        let mut turner = Turner::default();
        assert!(turner.step(&spec, [1.0, 0.0], 0.01) < 0.0);
        assert_eq!(turner.step(&spec, [1.0, 0.0], 0.01), 0.0);
        // Easing off isn't letting go.
        assert_eq!(turner.step(&spec, [0.5, 0.0], 0.01), 0.0);
        assert_eq!(turner.step(&spec, [0.9, 0.0], 0.01), 0.0);
        turner.step(&spec, [0.0, 0.0], 0.01);
        let left = turner.step(&spec, [-1.0, 0.0], 0.01);
        assert!((left - 30f32.to_radians()).abs() < 1e-6);
        turner.step(&spec, [0.0, 0.0], 0.01);
        assert_eq!(turner.step(&spec, [0.71, 0.72], 0.01), 0.0);
    }

    #[test]
    fn a_smooth_turn_goes_as_far_as_the_stick_leans() {
        let spec = VrSticksSpec {
            turn: TurnMode::Smooth,
            ..Default::default()
        };
        let mut turner = Turner::default();
        let full = turner.step(&spec, [1.0, 0.0], 0.5);
        assert!((full + 60f32.to_radians()).abs() < 1e-5);
        assert_eq!(turner.step(&spec, [0.1, 0.0], 0.5), 0.0);
        assert!((turner.step(&spec, [0.6, 0.0], 0.5) - full * 0.5).abs() < 1e-5);
    }

    #[test]
    fn letting_the_stick_go_teleports_and_pulling_it_back_calls_it_off() {
        let mut aimer = Aimer::default();
        assert_eq!(aimer.step([0.0, 0.5]), Teleport::Rest);
        assert_eq!(aimer.step([0.0, 0.9]), Teleport::Aim);
        assert_eq!(aimer.step([0.4, 0.5]), Teleport::Aim);
        assert_eq!(aimer.step([0.1, 0.1]), Teleport::Go);
        assert_eq!(aimer.step([0.0, 0.0]), Teleport::Rest);

        assert_eq!(aimer.step([0.0, 1.0]), Teleport::Aim);
        assert_eq!(aimer.step([0.0, -0.8]), Teleport::Off);
        // Held forward again on the way: still off until it rests.
        assert_eq!(aimer.step([0.0, 1.0]), Teleport::Rest);
        assert_eq!(aimer.step([0.0, 0.0]), Teleport::Rest);
        assert_eq!(aimer.step([0.0, 1.0]), Teleport::Aim);
        // A sideways push is a turn.
        let mut aimer = Aimer::default();
        assert_eq!(aimer.step([0.9, 0.75]), Teleport::Rest);
    }

    /// Flat ground at y = 0.
    fn ground(a: Vec3, b: Vec3) -> Option<(Vec3, Vec3)> {
        (a.y > 0.0 && b.y <= 0.0).then(|| (a.lerp(b, a.y / (a.y - b.y)), Vec3::Y))
    }

    #[test]
    fn an_arc_lands_about_its_range_away_on_flat_ground() {
        let up = Vec3::new(0.0, 1.0, -1.0);
        let thrown = arc(Vec3::new(0.0, 0.01, 0.0), up, 8.0, 45.0, ground, |_| true);
        let landing = thrown.landing.unwrap();
        assert!((landing.z + 8.0).abs() < 0.5, "{landing}");
        assert!(landing.y.abs() < 1e-5);
        assert_eq!(*thrown.points.last().unwrap(), landing);
    }

    #[test]
    fn an_arc_lands_only_where_somebody_can_stand() {
        let from = Vec3::new(0.0, 1.2, 0.0);
        let along = Vec3::NEG_Z;
        assert!(
            arc(from, along, 8.0, 45.0, ground, |_| false)
                .landing
                .is_none()
        );
        // A wall stops it.
        let wall = |a: Vec3, b: Vec3| {
            (a.z > -1.0 && b.z <= -1.0).then(|| (Vec3::new(0.0, 1.0, -1.0), Vec3::Z))
        };
        let stopped = arc(from, along, 8.0, 45.0, wall, |_| true);
        assert!(stopped.landing.is_none());
        assert_eq!(stopped.points.last().unwrap().z, -1.0);
        // Over a drop with no bottom it ends in the air.
        let lost = arc(from, along, 8.0, 45.0, |_, _| None, |_| true);
        assert!(lost.landing.is_none());
        assert_eq!(lost.points.len(), ARC_STEPS + 1);
    }

    #[test]
    fn walking_the_room_moves_the_body_and_never_the_origin() {
        let mut room = Room::default();
        assert_eq!(room.follow([5.0, 5.0]), [0.0, 0.0]);
        let mut body = [10.0, 0.0];
        let start = room.origin(body);
        for step in 1..=10 {
            let wanted = room.follow([5.0 + step as f32 * 0.1, 5.0]);
            // A wall at x = 10.5 stops the body, not the head.
            let went = [(10.5 - body[0]).min(wanted[0]), wanted[1]];
            room.went(wanted, went);
            body = [body[0] + went[0], body[1] + went[1]];
            let origin = room.origin(body);
            assert!((origin[0] - start[0]).abs() < 1e-5 && origin[1] == start[1]);
        }
        assert!((room.lag()[0] - 0.5).abs() < 1e-5);
        // Stepping back out of the wall, the body only follows once the head
        // is back on its side.
        let back = room.follow([5.5, 5.0]);
        assert!(back[0].abs() < 1e-5, "{back:?}");
    }

    #[test]
    fn a_player_crouches_against_their_own_height() {
        let mut room = Room::default();
        assert_eq!(room.stature(0.0), None);
        assert!((room.stature(1.1).unwrap() - 1.22).abs() < 1e-5);
        // A child isn't crouching just for being small.
        assert!(!room.crouched());
        room.stature(0.7);
        assert!(room.crouched());
        room.stature(0.8);
        assert!(room.crouched());
        room.stature(0.9);
        assert!(!room.crouched());
    }

    #[test]
    fn what_the_player_chose_goes_over_any_actors_settings() {
        reset();
        let with = |sticks| Play {
            sticks,
            ..Play::default()
        };
        let both = with(Some(VrSticksSpec::default()));
        choose(0, "Vignette", 300.0);
        choose(0, "smooth turning", 1.0);
        choose(0, "snap turning", 0.0);
        let play = chosen(0, both);
        assert_eq!(play.player.vignette, 100.0);
        assert_eq!(play.sticks.unwrap().turn, TurnMode::Smooth);
        assert_eq!(setting(0, "vignette"), 100.0);
        assert_eq!(setting(0, "smooth turning"), 1.0);
        choose(0, "vignette", 20.0);
        assert_eq!(setting(0, "vignette"), 20.0);
        choose(0, "smooth turning", 0.0);
        assert_eq!(chosen(0, both).sticks.unwrap().turn, TurnMode::Off);
        // A game without the sticks never gets them from a setting.
        choose(0, "stick walking", 1.0);
        assert_eq!(chosen(0, with(None)).sticks, None);
        assert_eq!(setting(0, "stick walking"), 0.0);
        reset();
        assert_eq!(setting(0, "vignette"), 50.0);
    }

    #[test]
    fn every_setting_is_one_components() {
        for name in SETTINGS {
            let player = VrPlayerSpec::default().get(name);
            let sticks = VrSticksSpec::default().get(name);
            assert!(player.is_some() != sticks.is_some(), "{name}");
        }
    }
}
