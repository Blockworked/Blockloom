//! One step of everything that moves in space curved all ways.
//!
//! Nothing here turns a mover or a prop because of where it is. Each is
//! carried straight along the way it really takes, piece by piece, and what
//! that does to its direction is the space's doing.

use super::free::{Footing, MoverSpec, Moves, PropSpec, Steered};
use super::kernel::Way;
use super::kernel::volume::{Body, Pose, Quat, Shape, V3, Volume, about, angle, chain};
use super::space::SpaceWorld;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How far anything keeps from what it slides along.
const CLEAR: f64 = 0.01;
/// The fastest anything goes, metres a second. A step is swept whole, so this
/// only keeps numbers sane.
pub const FASTEST: f64 = 2000.0;
/// How far a held thing may trail before it slips out of the hand.
const SLIP: f64 = 1.5;

/// What somebody steering asks for in one step.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Steer {
    /// Right, up and back, no longer than 1.
    pub wish: V3,
    pub sprint: bool,
    pub jump: bool,
    /// Radians to the right and up since the last step.
    pub look: [f64; 2],
    /// -1 to 1, to the right.
    pub roll: f64,
}

/// What a mover has in hand.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Held {
    pub prop: String,
    /// How it is turned against its carrier's steady frame.
    pub turn: Quat,
}

/// Someone going through space.
#[derive(Debug, Clone, PartialEq)]
pub struct Mover {
    pub spec: MoverSpec,
    pub pose: Pose,
    /// Metres a second along its own right, up and back.
    pub velocity: V3,
    /// How far a walker looks up, radians.
    pub pitch: f64,
    /// The frame it set out with, carried along but never turned by looking
    /// about, against its own.
    pub steady: Quat,
    pub grounded: bool,
    /// The way up of what it last stood on, in its own directions.
    footing: V3,
    /// Which solid that is, while it stands there.
    stands: Option<usize>,
    pub holding: Option<Held>,
    /// What a script asked for, until it asks for something else.
    pub asked: Steer,
    /// Metres gone.
    pub gone: f64,
    /// Whether it was caught between things with no way out, or went further
    /// than could be told for sure.
    pub trouble: Option<&'static str>,
}

/// Something adrift.
#[derive(Debug, Clone, PartialEq)]
pub struct Prop {
    pub spec: PropSpec,
    pub pose: Pose,
    pub velocity: V3,
    /// Radians a second about its own right, up and back.
    pub spin: V3,
    pub holder: Option<String>,
    /// Metres it was carried since it was last picked up.
    pub carried: f64,
    /// Who just let it go and is still in its way.
    leaving: Option<String>,
}

/// A straight way something is taken along, turning evenly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Glide {
    #[serde(with = "pose_wire")]
    pub from: Pose,
    #[serde(with = "pose_wire")]
    pub to: Pose,
    pub seconds: f64,
    pub gone: f64,
}

/// Where everything that moves is, for a save. All of it is numbers the space
/// itself is made of, so nothing is rounded to what an author could type.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Saved {
    /// The space it was saved in. Places in another one mean nothing.
    pub geometry: super::Geometry,
    #[serde(default)]
    pub movers: BTreeMap<String, SavedMover>,
    #[serde(default)]
    pub props: BTreeMap<String, SavedProp>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub glides: BTreeMap<String, Glide>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedMover {
    #[serde(with = "pose_wire")]
    pub pose: Pose,
    pub velocity: V3,
    pub pitch: f64,
    pub steady: Quat,
    #[serde(default)]
    pub holding: Option<Held>,
    #[serde(default)]
    pub gone: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedProp {
    #[serde(with = "pose_wire")]
    pub pose: Pose,
    pub velocity: V3,
    pub spin: V3,
    #[serde(default)]
    pub carried: f64,
}

mod pose_wire {
    use super::Pose;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(pose: &Pose, s: S) -> Result<S::Ok, S::Error> {
        pose.0.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Pose, D::Error> {
        Ok(Pose(Deserialize::deserialize(d)?))
    }
}

const STILL: Quat = [0.0, 0.0, 0.0, 1.0];

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn long(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn times(a: V3, by: f64) -> V3 {
    a.map(|v| v * by)
}

fn plus(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn less(a: V3, b: V3) -> V3 {
    plus(a, times(b, -1.0))
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn back(q: Quat) -> Quat {
    [-q[0], -q[1], -q[2], q[3]]
}

/// A direction turned.
pub fn turned(q: Quat, v: V3) -> V3 {
    glam::DQuat::from_array(q)
        .mul_vec3(glam::DVec3::from_array(v))
        .to_array()
}

/// The shortest turn that brings one direction to another.
fn bring(from: V3, to: V3) -> Quat {
    glam::DQuat::from_rotation_arc(glam::DVec3::from_array(from), glam::DVec3::from_array(to))
        .to_array()
}

/// No longer than `most`.
fn capped(v: V3, most: f64) -> V3 {
    let n = long(v);
    if n > most { times(v, most / n) } else { v }
}

impl Mover {
    pub fn new(_space: &Volume, spec: MoverSpec, pose: Pose) -> Self {
        Self {
            spec,
            pose,
            velocity: [0.0; 3],
            pitch: 0.0,
            steady: STILL,
            grounded: false,
            stands: None,
            footing: [0.0, 1.0, 0.0],
            holding: None,
            asked: Steer::default(),
            gone: 0.0,
            trouble: None,
        }
    }

    pub fn body(&self) -> Body {
        Body {
            shape: super::space::capsule(&self.spec),
            clear: CLEAR,
        }
    }

    /// What it sees from: its eye, looking along its own ahead.
    pub fn eye(&self, space: &Volume) -> Pose {
        let up = space.go([0.0, self.spec.eye.into(), 0.0]);
        let look = Pose::turned(about([1.0, 0.0, 0.0], self.pitch));
        space.tidy(&space.times(&space.times(&self.pose, &up), &look))
    }

    /// Turns it where it is. What it goes along with and what it keeps steady
    /// don't turn with it.
    pub fn turn(&mut self, space: &Volume, by: Quat) {
        self.pose = space.tidy(&space.times(&self.pose, &Pose::turned(by)));
        let undo = back(by);
        self.velocity = turned(undo, self.velocity);
        self.footing = turned(undo, self.footing);
        self.steady = chain(undo, self.steady);
    }

    /// The frame it carries without turning it, where it is.
    pub fn steady_pose(&self, space: &Volume) -> Pose {
        space.times(&self.pose, &Pose::turned(self.steady))
    }
}

impl Prop {
    pub fn new(spec: PropSpec, pose: Pose) -> Self {
        Self {
            spec,
            pose,
            velocity: [0.0; 3],
            spin: [0.0; 3],
            holder: None,
            carried: 0.0,
            leaving: None,
        }
    }
}

/// What a collision is between.
pub(super) struct Weight {
    /// One over the mass; nothing moves scenery.
    light: f64,
    /// One over how hard it is to turn.
    pub(super) loose: f64,
}

impl SpaceWorld {
    /// One step of everything: what is taken along, then movers, then what
    /// they carry and what drifts.
    pub fn step(&mut self, steer: &BTreeMap<String, Steer>) {
        let ids: Vec<String> = self.movers.keys().cloned().collect();
        for id in &ids {
            let Some(mover) = self.movers.get(id) else {
                continue;
            };
            let with = match mover.spec.steered {
                Steered::Player => steer.get(id).copied().unwrap_or_default(),
                Steered::Script => mover.asked,
            };
            if let Some(mover) = self.movers.get_mut(id) {
                mover.asked.jump = false;
                mover.asked.look = [0.0; 2];
            }
            self.go(id, &with);
        }
        for id in &ids {
            self.bring_along(id);
        }
        for id in self.props.keys().cloned().collect::<Vec<_>>() {
            if self.props[&id].holder.is_none() {
                self.drift(&id);
            }
        }
    }

    /// Whether one of two just let go of the other, and they still overlap.
    pub(super) fn parting(&self, a: &str, b: &str) -> bool {
        let left = |prop: &str, who: &str| {
            (self.props.get(prop)).is_some_and(|p| p.leaving.as_deref() == Some(who))
        };
        left(a, b) || left(b, a)
    }

    /// Forgets what moved in the step before. Call it first.
    pub fn begin(&mut self) {
        let parted: Vec<String> = (self.props.iter())
            .filter(|(id, p)| {
                p.leaving.as_ref().is_some_and(|who| {
                    !(self.of(id).iter()).any(|&i| {
                        let mine = self.world.others[i];
                        (self.of(who).iter()).any(|&j| {
                            self.apart(&mine.shape, &mine.pose, j, CLEAR * 2.0)
                                .is_some()
                        })
                    })
                })
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in parted {
            if let Some(prop) = self.props.get_mut(&id) {
                prop.leaving = None;
            }
        }
        for other in &mut self.world.others {
            other.before = None;
        }
    }

    /// Takes everything that is on a straight way a step further.
    pub fn glide(&mut self) {
        let space = *self.space();
        let dt = self.timestep;
        for id in self.glides.keys().cloned().collect::<Vec<_>>() {
            let Some(glide) = self.glides.get_mut(&id) else {
                continue;
            };
            glide.gone += dt;
            let share = (glide.gone / glide.seconds.max(1e-9)).min(1.0);
            let pose = if share >= 1.0 {
                glide.to
            } else {
                space.between(&glide.from, &glide.to, share)
            };
            if share >= 1.0 {
                self.glides.remove(&id);
            }
            self.put(&id, pose, true);
        }
    }

    /// Takes an actor straight to a pose. Nothing at opposite ends of a
    /// sphere, where there is no one way.
    pub fn send(&mut self, actor: &str, to: Pose, seconds: f64) -> Result<(), &'static str> {
        let Some(&from) = self.pose(actor) else {
            return Err("That actor isn't in this space");
        };
        if self.space().way(&from, to.at()).way == Way::Every {
            return Err(
                "That is straight across the sphere, so every way is as short: go somewhere on the way first",
            );
        }
        if seconds <= 0.0 {
            self.glides.remove(actor);
            self.put(actor, to, false);
            return Ok(());
        }
        let glide = Glide {
            from,
            to,
            seconds,
            gone: 0.0,
        };
        self.glides.insert(actor.to_string(), glide);
        Ok(())
    }

    pub fn stop(&mut self, actor: &str) {
        self.glides.remove(actor);
    }

    /// Up where a thing is, in its own directions: away from the scene's
    /// sheet. Where there is none, its own.
    fn up_at(&self, pose: &Pose) -> V3 {
        self.space().up(pose).unwrap_or([0.0, 1.0, 0.0])
    }

    /// Keeps a pose inside the edge, and says whether it had to.
    fn within(&self, pose: &Pose) -> (Pose, Option<V3>) {
        let space = self.space();
        let edge = f64::from(self.geometry.edge);
        if space.distance(Pose::MIDDLE.at(), pose.at()) <= edge {
            return (*pose, None);
        }
        let home = space.way(pose, Pose::MIDDLE.at());
        if home.way == Way::Every {
            return (*pose, None);
        }
        let inward = times(home.along, 1.0 / home.distance);
        let pose = space.travel(pose, times(inward, home.distance - edge));
        (space.tidy(&pose), Some(inward))
    }

    fn go(&mut self, id: &str, steer: &Steer) {
        let space = *self.space();
        let dt = self.timestep;
        let Some(mut me) = self.movers.get(id).cloned() else {
            return;
        };
        let was = me.pose;
        let filter = self.filter_of(id);
        let held = me.holding.as_ref().map(|h| h.prop.clone());
        let mut look = steer.look;
        if !look.iter().all(|v| v.is_finite()) {
            look = [0.0; 2];
        }
        let walks = me.spec.moves == Moves::Walk;
        let ride = self.ride(&mut me);
        if walks {
            me.turn(&space, about([0.0, 1.0, 0.0], -look[0]));
            me.pitch = (me.pitch + look[1]).clamp(-1.55, 1.55);
            self.stand_up(id, &mut me, &filter);
        } else {
            let roll = steer.roll.clamp(-1.0, 1.0) * f64::from(me.spec.roll).to_radians() * dt;
            let yaw = about([0.0, 1.0, 0.0], -look[0]);
            let pitch = about([1.0, 0.0, 0.0], look[1]);
            let roll = about([0.0, 0.0, 1.0], -roll);
            let mut turns = me.clone();
            turns.turn(&space, chain(chain(yaw, pitch), roll));
            turns.pitch = 0.0;
            if self.can_turn(id, &me.body(), &me.pose, &turns.pose, &filter) {
                me = turns;
            }
        }
        let fast = f64::from(if steer.sprint {
            me.spec.sprint
        } else {
            me.spec.speed
        });
        let wish = if steer.wish.iter().all(|v| v.is_finite()) {
            times(capped(steer.wish, 1.0), fast)
        } else {
            [0.0; 3]
        };
        let keep = (-f64::from(me.spec.grip) * dt).exp();
        let body = me.body();
        let pull = self.gravity;
        if walks {
            let up = [0.0, 1.0, 0.0];
            let over = |v: V3| less(v, times(up, v[1]));
            let keep = if me.grounded {
                keep
            } else {
                keep.sqrt().sqrt()
            };
            let mut rise = me.velocity[1];
            if me.grounded && steer.jump {
                // It leaves with what it stood on still under its feet's pace.
                let pace = times(ride, 1.0 / dt);
                me.velocity = plus(me.velocity, over(pace));
                rise = (2.0 * pull * f64::from(me.spec.jump)).sqrt() + pace[1].max(0.0);
                me.grounded = false;
            } else if me.grounded {
                rise = 0.0;
            } else {
                rise -= pull * dt;
            }
            let flat = plus(
                times(over(me.velocity), keep),
                times(over(wish), 1.0 - keep),
            );
            me.velocity = plus(flat, times(up, rise));
        } else {
            me.velocity = plus(times(me.velocity, keep), times(wish, 1.0 - keep));
        }
        me.velocity = capped(me.velocity, FASTEST);
        // What carries it holds it up from below, as friction would: pushed
        // out of a tipping deck it would creep off it.
        let deck = (me.stands).filter(|&i| {
            walks
                && me.grounded
                && self.world.others[i].before.is_some()
                && !self.props.contains_key(&self.things[i].actor)
        });
        let skip = |i: usize| {
            deck == Some(i)
                || self.lets_by(id, &filter, i)
                || held.as_deref() == Some(self.root(&self.things[i].actor))
        };
        let along = plus(times(me.velocity, dt), ride);
        let mut moved = self.world.go(&body, &me.pose, along, &skip);
        if let Some(deck) = deck {
            moved.pose = self.on_deck(&body, moved.pose, deck, &skip);
        }
        if walks {
            moved = self.step_up(&me, &body, along, moved, &skip);
        }
        me.trouble = match moved.stuck {
            super::kernel::volume::Stuck::No => None,
            super::kernel::volume::Stuck::Unsure => {
                Some("went too far in one step to follow for sure, so it was stopped short")
            }
            super::kernel::volume::Stuck::Caught => Some("is caught between things"),
        };
        me.pose = moved.pose;
        // What it was carried along by isn't speed of its own.
        let hit = times(less(moved.left, ride), 1.0 / dt);
        // Whatever it ran into is pushed, before its own speed is cut.
        let pushes: Vec<(usize, V3, super::kernel::volume::V4)> = (moved.touches.iter())
            .map(|t| (t.other, t.away, t.at))
            .collect();
        let speed = me.velocity;
        me.velocity = hit;
        for (other, away, at) in pushes {
            self.shove(&me, speed, other, away, at);
        }
        if walks {
            self.land(&mut me, &body, steer.jump, &filter, id, held.as_deref());
        }
        let (pose, inward) = self.within(&me.pose);
        me.pose = pose;
        if let Some(inward) = inward {
            let out = dot(me.velocity, inward).min(0.0);
            me.velocity = less(me.velocity, times(inward, out));
        }
        me.gone += space.distance(was.at(), me.pose.at());
        let pose = me.pose;
        self.movers.insert(id.to_string(), me);
        self.put(id, pose, true);
    }

    fn can_turn(
        &self,
        id: &str,
        body: &Body,
        from: &Pose,
        to: &Pose,
        filter: &crate::physics::ColliderFilter,
    ) -> bool {
        // A ball can always turn.
        body.shape.core == super::kernel::volume::Core::Point
            || self
                .world
                .turns(body, from, to, &|i| self.lets_by(id, filter, i))
    }

    /// Brings a walker upright a little, if there is room.
    fn stand_up(&self, id: &str, me: &mut Mover, filter: &crate::physics::ColliderFilter) {
        let want = match me.spec.footing {
            Footing::Scene => self.up_at(&me.pose),
            Footing::Surface => me.footing,
        };
        let full = bring([0.0, 1.0, 0.0], want);
        let off = angle(full);
        if off < 1e-9 {
            return;
        }
        let share = (6.0 * self.timestep / off).min(1.0);
        let axis = {
            let n = long([full[0], full[1], full[2]]);
            if n < 1e-12 {
                [1.0, 0.0, 0.0]
            } else {
                let flip = if full[3] < 0.0 { -1.0 } else { 1.0 };
                [full[0] / n * flip, full[1] / n * flip, full[2] / n * flip]
            }
        };
        // About the round of its foot, so that stays where it stands.
        let space = self.space();
        let high = f64::from(me.spec.height) * 0.5 - f64::from(me.spec.radius);
        let mut turns = me.clone();
        turns.pose = space.travel(&turns.pose, [0.0, -high, 0.0]);
        turns.turn(space, about(axis, off * share));
        turns.pose = space.tidy(&space.travel(&turns.pose, [0.0, high, 0.0]));
        let gap = Body {
            clear: 0.0,
            ..me.body()
        };
        if self.can_turn(id, &gap, &me.pose, &turns.pose, filter) {
            *me = turns;
        }
    }

    /// Goes up a step that is in the way, where that gets it further.
    fn step_up(
        &self,
        me: &Mover,
        body: &Body,
        along: V3,
        moved: super::kernel::volume::Moved,
        skip: &dyn Fn(usize) -> bool,
    ) -> super::kernel::volume::Moved {
        let space = self.space();
        let high = f64::from(me.spec.step);
        let flat = [along[0], 0.0, along[2]];
        let steep = f64::from(me.spec.slope).to_radians().cos();
        let blocked = (moved.touches.iter()).any(|t| t.away[1] < steep && dot(t.away, flat) < 0.0);
        if !me.grounded || high <= 0.0 || !blocked || long(flat) < 1e-6 {
            return moved;
        }
        // Whether there is a floor to stand on, as far ahead as its foot is
        // round.
        let ahead = times(flat, f64::from(me.spec.radius) / long(flat));
        let up = self.world.go(body, &me.pose, [0.0, high, 0.0], skip);
        let over = self.world.go(body, &up.pose, ahead, skip);
        let risen = space.distance(me.pose.at(), up.pose.at());
        let down = self
            .world
            .go(body, &over.pose, [0.0, -risen - CLEAR, 0.0], skip);
        let on = down.touches.iter().any(|t| t.away[1] >= steep);
        let rise = risen - space.distance(over.pose.at(), down.pose.at());
        if !on || over.length < long(ahead) * 0.5 || rise < 1e-3 {
            return moved;
        }
        // Up it smoothly, and on.
        let lift = (rise + CLEAR).min((long(flat) * 1.5).max(0.01));
        let lifted = self.world.go(body, &me.pose, [0.0, lift, 0.0], skip);
        super::kernel::volume::Moved {
            left: along,
            touches: Vec::new(),
            ..self.world.go(body, &lifted.pose, flat, skip)
        }
    }

    /// Straight up until it is clear of what carries it.
    fn on_deck(
        &self,
        body: &Body,
        mut pose: Pose,
        deck: usize,
        skip: &dyn Fn(usize) -> bool,
    ) -> Pose {
        let on = &self.world.others[deck];
        for _ in 0..4 {
            let gap =
                super::kernel::volume::gap(self.space(), &body.shape, &pose, &on.shape, &on.pose);
            let short = body.clear - gap.distance;
            if short < 1e-6 || gap.away[1] < 0.2 {
                break;
            }
            let up = [0.0, (short / gap.away[1]).min(0.5), 0.0];
            pose = self.world.go(body, &pose, up, skip).pose;
        }
        pose
    }

    /// How far what a walker stands on took it along in this step, in its own
    /// directions. Turns it as much as that turned.
    fn ride(&self, me: &mut Mover) -> V3 {
        let Some(other) = (me.stands.filter(|_| me.grounded)).map(|i| &self.world.others[i]) else {
            return [0.0; 3];
        };
        let Some(before) = other.before else {
            return [0.0; 3];
        };
        let space = *self.space();
        let went = space.times(&other.pose, &space.back(&before));
        let to = space.times(&went, &me.pose);
        let way = space.way(&me.pose, to.at()).along;
        if let Some(q) = space.turn_between(&me.pose, &to) {
            let yaw = 2.0 * q[1].atan2(q[3]);
            if yaw.abs() > 1e-9 {
                me.turn(&space, about([0.0, 1.0, 0.0], yaw));
            }
        }
        way
    }

    /// Finds what a walker stands on, and keeps it there over edges and down
    /// slopes.
    fn land(
        &self,
        me: &mut Mover,
        body: &Body,
        jumped: bool,
        filter: &crate::physics::ColliderFilter,
        id: &str,
        held: Option<&str>,
    ) {
        let skip = |i: usize| {
            self.lets_by(id, filter, i) || held == Some(self.root(&self.things[i].actor))
        };
        let steep = f64::from(me.spec.slope).to_radians().cos();
        let was = me.grounded;
        me.grounded = false;
        me.stands = None;
        if me.velocity[1] > 1e-3 && (jumped || !was) {
            return;
        }
        let reach = if was {
            f64::from(me.spec.step).max(CLEAR * 3.0)
        } else {
            CLEAR * 3.0
        };
        let (share, met) = self
            .world
            .meets(&body.shape, &me.pose, [0.0, -reach, 0.0], &skip);
        let Some((under, found)) = met else {
            return;
        };
        let mut footing = found.away;
        if footing[1] < steep {
            // On the rim of something: that holds if the top of it would.
            let over = long([footing[0], 0.0, footing[2]]).max(1e-9);
            let r = f64::from(me.spec.radius);
            let in_by = [
                -footing[0] / over * r * 1.05,
                0.0,
                -footing[2] / over * r * 1.05,
            ];
            let low = f64::from(me.spec.step) - f64::from(me.spec.height) * 0.5;
            let space = self.space();
            let from = space.travel(&space.travel(&me.pose, in_by), [0.0, low + 0.05, 0.0]);
            let top = self.world.meets(
                &Shape::ball(0.02),
                &from,
                [0.0, -f64::from(me.spec.step) - reach - 0.05, 0.0],
                &skip,
            );
            match top {
                (gone, Some((_, top))) if gone > 0.0 && top.away[1] >= steep => footing = top.away,
                _ => return,
            }
        }
        me.grounded = true;
        me.stands = Some(under);
        me.velocity[1] = 0.0;
        me.footing = footing;
        let down = (reach * share - CLEAR).max(0.0);
        if down > 1e-9 {
            me.pose = self
                .space()
                .tidy(&self.space().travel(&me.pose, [0.0, -down, 0.0]));
        }
    }

    pub(super) fn weight(&self, actor: &str) -> Weight {
        match self.props.get(actor) {
            Some(prop) if prop.holder.is_none() => {
                let light = 1.0 / f64::from(prop.spec.mass);
                let size = (self.of(actor).first())
                    .map_or(0.3, |&i| self.things[i].look.reach(self.space()));
                Weight {
                    light,
                    loose: light / (0.4 * size * size * 0.5).max(1e-6),
                }
            }
            _ => Weight {
                light: 0.0,
                loose: 0.0,
            },
        }
    }

    /// Gives a push to whoever owns a solid. `by` is in the directions of
    /// whoever stands at `from`, and is carried over straight.
    fn push(&mut self, actor: &str, from: &Pose, at: super::kernel::volume::V4, by: V3) {
        let space = *self.space();
        let weight = self.weight(actor);
        if weight.light == 0.0 {
            return;
        }
        let Some(prop) = self.props.get_mut(actor) else {
            return;
        };
        let Some(turn) = space.turn_between(&prop.pose, from) else {
            return;
        };
        let by = turned(turn, by);
        let arm = space.way(&prop.pose, at).along;
        prop.velocity = plus(prop.velocity, times(by, weight.light));
        prop.spin = capped(plus(prop.spin, times(cross(arm, by), weight.loose)), 20.0);
    }

    /// How fast a solid comes along at a spot, in the directions of whoever
    /// stands at `from`.
    fn speed_of(&self, i: usize, from: &Pose, at: super::kernel::volume::V4) -> V3 {
        let space = self.space();
        let actor = &self.things[i].actor;
        let (on, flow, spin) =
            if let Some(prop) = self.props.get(actor).filter(|p| p.holder.is_none()) {
                (prop.pose, prop.velocity, prop.spin)
            } else {
                let other = &self.world.others[i];
                let Some(before) = other.before else {
                    return [0.0; 3];
                };
                let (along, turn) = space.type_out(&space.times(&space.back(&before), &other.pose));
                let by = angle(turn);
                let n = long([turn[0], turn[1], turn[2]]).max(1e-12);
                let axis = [turn[0] / n, turn[1] / n, turn[2] / n];
                let per = 1.0 / self.timestep;
                (other.pose, times(along, per), times(axis, by * per))
            };
        let arm = space.way(&on, at).along;
        let there = plus(flow, cross(spin, arm));
        match space.turn_between(from, &on) {
            Some(turn) => turned(turn, there),
            None => [0.0; 3],
        }
    }

    /// A mover that ran into something loose sets it going.
    fn shove(
        &mut self,
        me: &Mover,
        speed: V3,
        other: usize,
        away: V3,
        at: super::kernel::volume::V4,
    ) {
        let actor = self.things[other].actor.clone();
        let weight = self.weight(&actor);
        if weight.light == 0.0 {
            return;
        }
        let over = less(speed, self.speed_of(other, &me.pose, at));
        let into = -dot(over, away);
        if into <= 0.0 {
            return;
        }
        let mine = 1.0 / f64::from(me.spec.mass).max(1e-3);
        let hard = into / (weight.light + mine);
        self.push(&actor, &me.pose, at, times(away, -hard));
    }

    /// Something adrift goes on for a step.
    fn drift(&mut self, id: &str) {
        let space = *self.space();
        let dt = self.timestep;
        let Some(mut me) = self.props.get(id).cloned() else {
            return;
        };
        let Some(&i) = self.of(id).first() else {
            return;
        };
        if self.glides.contains_key(id) {
            return;
        }
        if me.spec.falls {
            let down = times(self.up_at(&me.pose), -self.gravity * dt);
            me.velocity = plus(me.velocity, down);
        }
        me.velocity = capped(
            times(me.velocity, (-f64::from(me.spec.drag) * dt).exp()),
            FASTEST,
        );
        me.spin = times(me.spin, (-f64::from(me.spec.spin_drag) * dt).exp());
        let moving = long(me.velocity) > 1e-5 || long(me.spin) > 1e-5;
        let pushed = self.world.others.iter().any(|o| o.before.is_some());
        if !moving && !pushed {
            me.velocity = [0.0; 3];
            me.spin = [0.0; 3];
            self.props.insert(id.to_string(), me);
            return;
        }
        let filter = self.filter_of(id);
        let body = Body {
            shape: self.world.others[i].shape,
            clear: CLEAR,
        };
        // The solid may sit off its actor's own middle.
        let offset = self.things[i].offset;
        let skip = |j: usize| self.lets_by(id, &filter, j);
        let fast = long(me.spin);
        if fast > 1e-9 {
            let by = about(times(me.spin, 1.0 / fast), fast * dt);
            let next = space.times(&me.pose, &Pose::turned(by));
            let (a, b) = (space.times(&me.pose, &offset), space.times(&next, &offset));
            let tight = Body {
                clear: CLEAR * 0.5,
                ..body
            };
            if body.shape.core == super::kernel::volume::Core::Point
                || self.world.turns(&tight, &a, &b, &skip)
            {
                me.pose = space.tidy(&next);
                me.velocity = turned(back(by), me.velocity);
            } else {
                me.spin = times(me.spin, 0.5);
            }
        }
        let at = space.times(&me.pose, &offset);
        // The way the actor's middle goes, in the solid's own directions.
        let lay = offset.turn();
        let along = times(turned(back(lay), me.velocity), dt);
        let moved = self.world.go(&body, &at, along, &skip);
        let pose = space.tidy(&space.times(&moved.pose, &space.back(&offset)));
        let weight = self.weight(id);
        let mut seen: Vec<usize> = Vec::new();
        for touch in &moved.touches {
            if seen.contains(&touch.other) {
                continue;
            }
            seen.push(touch.other);
            let other = self.things[touch.other].actor.clone();
            let away = turned(lay, touch.away);
            let arm = space.way(&pose, touch.at).along;
            let over = less(
                plus(me.velocity, cross(me.spin, arm)),
                self.speed_of(touch.other, &pose, touch.at),
            );
            let into = -dot(over, away);
            if into <= 0.0 {
                continue;
            }
            let theirs = self.weight(&other);
            let side = cross(arm, away);
            let share =
                weight.light + theirs.light + dot(side, side) * (weight.loose + theirs.loose);
            // Slow ones come to rest rather than trembling.
            let bounce = if into > 0.4 {
                f64::from(me.spec.bounce)
            } else {
                0.0
            };
            let hard = (1.0 + bounce) * into / share;
            let slip = plus(over, times(away, into));
            let drag = if long(slip) > 1e-6 {
                let most = long(slip) / share;
                times(
                    slip,
                    -(f64::from(me.spec.friction) * hard).min(most) / long(slip),
                )
            } else {
                [0.0; 3]
            };
            let by = plus(times(away, hard), drag);
            me.velocity = plus(me.velocity, times(by, weight.light));
            me.spin = capped(plus(me.spin, times(cross(arm, by), weight.loose)), 20.0);
            self.push(&other, &pose, touch.at, times(by, -1.0));
        }
        let (pose, inward) = self.within(&pose);
        if let Some(inward) = inward {
            let out = dot(me.velocity, inward).min(0.0);
            me.velocity = less(
                me.velocity,
                times(inward, out * (1.0 + f64::from(me.spec.bounce))),
            );
        }
        me.pose = pose;
        self.props.insert(id.to_string(), me);
        self.put(id, pose, true);
    }

    /// Where a mover holds things, in its own directions.
    fn hand(&self, me: &Mover, spec: &PropSpec) -> V3 {
        let space = self.space();
        let eye = space.times(
            &space.go([0.0, me.spec.eye.into(), 0.0]),
            &Pose::turned(about([1.0, 0.0, 0.0], me.pitch)),
        );
        let hand = space.travel(&eye, [0.0, 0.0, -f64::from(spec.hold)]);
        space.log(hand.at()).along
    }

    /// How a held thing is turned where it is now: as its carrier's steady
    /// frame is, brought straight to it.
    fn kept(&self, me: &Mover, held: &Held, spec: &PropSpec, at: V3) -> Pose {
        let space = self.space();
        let turn = if spec.steady {
            chain(me.steady, held.turn)
        } else {
            chain(about([1.0, 0.0, 0.0], me.pitch), held.turn)
        };
        space.times(&space.times(&me.pose, &space.go(at)), &Pose::turned(turn))
    }

    /// Brings what a mover holds to its hand, as far as nothing is in the way.
    fn bring_along(&mut self, id: &str) {
        let space = *self.space();
        let Some(me) = self.movers.get(id).cloned() else {
            return;
        };
        let Some(held) = me.holding.clone() else {
            return;
        };
        let Some(mut prop) = self.props.get(&held.prop).cloned() else {
            if let Some(me) = self.movers.get_mut(id) {
                me.holding = None;
            }
            return;
        };
        let was = prop.pose;
        let want = self.hand(&me, &prop.spec);
        let filter = self.filter_of(&held.prop);
        let skip = |j: usize| {
            self.lets_by(&held.prop, &filter, j) || self.root(&self.things[j].actor) == id
        };
        let to = space.travel(&me.pose, want).at();
        let mut pose = prop.pose;
        if let Some(&i) = self.of(&held.prop).first() {
            let offset = self.things[i].offset;
            let body = Body {
                shape: self.world.others[i].shape,
                clear: CLEAR,
            };
            let at = space.times(&pose, &offset);
            let along = turned(back(offset.turn()), space.way(&pose, to).along);
            let moved = self.world.go(&body, &at, along, &skip);
            pose = space.times(&moved.pose, &space.back(&offset));
        } else {
            pose = space.travel(&pose, space.way(&pose, to).along);
        }
        let left = space.distance(pose.at(), to);
        let at = space.way(&me.pose, pose.at()).along;
        let kept = space.tidy(&self.kept(&me, &held, &prop.spec, at));
        prop.carried += space.distance(was.at(), kept.at());
        // It goes on at its hand's speed when it is let go.
        prop.velocity = match space.turn_between(&kept, &me.pose) {
            Some(turn) => turned(turn, me.velocity),
            None => [0.0; 3],
        };
        prop.spin = [0.0; 3];
        prop.pose = kept;
        let slipped = left > SLIP + f64::from(prop.spec.hold);
        if slipped {
            prop.holder = None;
            prop.leaving = Some(id.to_string());
            prop.velocity = [0.0; 3];
            if let Some(me) = self.movers.get_mut(id) {
                me.holding = None;
            }
        }
        self.props.insert(held.prop.clone(), prop);
        self.put(&held.prop, kept, true);
    }

    /// The prop a mover would pick up now: the nearest in reach that it sees,
    /// the one it looks at most directly first.
    pub fn in_reach(&self, id: &str) -> Option<String> {
        let space = self.space();
        let me = self.movers.get(id)?;
        let eye = me.eye(space);
        let solid = |i: usize| self.things[i].enabled && !self.things[i].trigger;
        // What it looks right at comes before anything nearer to the side.
        let ahead = super::kernel::volume::Ray::of(&eye, [0.0, 0.0, -1.0]);
        let most = (self.props.values()).fold(0.0, |a: f64, p| a.max(p.spec.reach.into()));
        let seen = self.sight(&ahead, most, &|i| {
            solid(i) && self.root(&self.things[i].actor) != id
        });
        if let Some((i, met)) = seen.first()
            && let Some((name, prop)) = self.props.get_key_value(self.root(&self.things[*i].actor))
            && prop.spec.carried
            && prop.holder.is_none()
            && met.distance <= prop.spec.reach.into()
        {
            return Some(name.clone());
        }
        let mut best: Option<(f64, &String)> = None;
        for (name, prop) in &self.props {
            if !prop.spec.carried || prop.holder.is_some() {
                continue;
            }
            let way = space.way(&eye, prop.pose.at());
            let size = (self.of(name).first()).map_or(0.0, |&i| self.things[i].look.reach(space));
            if way.distance - size > f64::from(prop.spec.reach) {
                continue;
            }
            // Nothing may be in between.
            let along = if way.distance > 1e-6 {
                times(way.along, 1.0 / way.distance)
            } else {
                [0.0, 0.0, -1.0]
            };
            if along[2] > 0.0 {
                continue;
            }
            let ray = super::kernel::volume::Ray::of(&eye, along);
            let hidden = self
                .sight(&ray, (way.distance - size).max(0.0), &|i| {
                    let who = self.root(&self.things[i].actor);
                    solid(i) && who != id && who != name
                })
                .first()
                .is_some();
            if hidden {
                continue;
            }
            let off = way.distance * (1.0 + 2.0 * (1.0 + along[2]));
            if best.is_none_or(|(b, _)| off < b) {
                best = Some((off, name));
            }
        }
        best.map(|(_, name)| name.clone())
    }

    /// Picks up what is in reach. It keeps the direction it has.
    pub fn grab(&mut self, id: &str) -> Result<Option<String>, String> {
        let Some(me) = self.movers.get(id) else {
            return Err("Only an actor with a SpaceMover picks things up".into());
        };
        if me.holding.is_some() {
            return Err("Its hands are full: let go of what it holds first".into());
        }
        let Some(name) = self.in_reach(id) else {
            return Ok(None);
        };
        self.take(id, &name)?;
        Ok(Some(name))
    }

    /// Puts a prop in a mover's hands, wherever it is now.
    pub fn take(&mut self, id: &str, name: &str) -> Result<(), String> {
        let space = *self.space();
        let (Some(me), Some(prop)) = (self.movers.get(id), self.props.get(name)) else {
            return Err("That can't be picked up: give it a SpaceProp".into());
        };
        let between = space
            .turn_between(&me.pose, &prop.pose)
            .ok_or("It is straight across the sphere: go nearer first")?;
        let frame = if prop.spec.steady {
            me.steady
        } else {
            about([1.0, 0.0, 0.0], me.pitch)
        };
        let turn = chain(back(frame), between);
        let held = Held {
            prop: name.to_string(),
            turn,
        };
        if let Some(prop) = self.props.get_mut(name) {
            prop.holder = Some(id.to_string());
            prop.carried = 0.0;
            prop.spin = [0.0; 3];
        }
        self.glides.remove(name);
        if let Some(me) = self.movers.get_mut(id) {
            me.holding = Some(held);
        }
        Ok(())
    }

    /// Lets go of what a mover holds, and sends it ahead at `speed`.
    pub fn release(&mut self, id: &str, speed: f64) -> Option<String> {
        let space = *self.space();
        let me = self.movers.get_mut(id)?;
        let held = me.holding.take()?;
        let eye = me.eye(&space);
        if let Some(prop) = self.props.get_mut(&held.prop) {
            prop.holder = None;
            prop.leaving = Some(id.to_string());
            if let Some(turn) = space.turn_between(&prop.pose, &eye) {
                let by = turned(turn, [0.0, 0.0, -speed]);
                prop.velocity = plus(prop.velocity, by);
            }
        }
        Some(held.prop)
    }

    /// Sets a mover or a prop going, in its own directions.
    pub fn set_velocity(&mut self, id: &str, velocity: V3) -> bool {
        if let Some(mover) = self.movers.get_mut(id) {
            mover.velocity = capped(velocity, FASTEST);
            mover.grounded = false;
            true
        } else if let Some(prop) = self.props.get_mut(id) {
            prop.velocity = capped(velocity, FASTEST);
            true
        } else {
            false
        }
    }

    pub fn set_spin(&mut self, id: &str, spin: V3) -> bool {
        match self.props.get_mut(id) {
            Some(prop) => {
                prop.spin = capped(spin, 20.0);
                true
            }
            None => false,
        }
    }

    /// Where the camera is for a mover: its eye, or behind it as far as
    /// nothing is in the way.
    pub fn view(&self, id: &str) -> Option<Pose> {
        let space = self.space();
        let me = self.movers.get(id)?;
        let eye = me.eye(space);
        let far = f64::from(me.spec.boom);
        if far <= 0.0 {
            return Some(eye);
        }
        let held = me.holding.as_ref().map(|h| h.prop.as_str());
        let filter = self.filter_of(id);
        let (share, _) = self
            .world
            .meets(&Shape::ball(0.15), &eye, [0.0, 0.0, far], &|i| {
                self.lets_by(id, &filter, i) || held == Some(self.root(&self.things[i].actor))
            });
        Some(space.tidy(&space.travel(&eye, [0.0, 0.0, far * share])))
    }

    /// Everything that moves, for a save.
    pub fn save(&self) -> Saved {
        Saved {
            geometry: self.geometry,
            movers: (self.movers.iter())
                .map(|(id, m)| {
                    let saved = SavedMover {
                        pose: m.pose,
                        velocity: m.velocity,
                        pitch: m.pitch,
                        steady: m.steady,
                        holding: m.holding.clone(),
                        gone: m.gone,
                    };
                    (id.clone(), saved)
                })
                .collect(),
            props: (self.props.iter())
                .map(|(id, p)| {
                    let saved = SavedProp {
                        pose: p.pose,
                        velocity: p.velocity,
                        spin: p.spin,
                        carried: p.carried,
                    };
                    (id.clone(), saved)
                })
                .collect(),
            glides: self.glides.clone(),
        }
    }

    /// Puts everything back where a save has it, or says why it can't.
    /// Nothing is moved unless all of it can be.
    pub fn load(&mut self, saved: &Saved) -> Result<(), String> {
        let space = *self.space();
        let (a, b) = (&saved.geometry, &self.geometry);
        if (a.curve, a.fills, a.radius, a.edge) != (b.curve, b.fills, b.radius, b.edge) {
            return Err("It was saved in a space of another shape or size".into());
        }
        let sound = |pose: &Pose, name: &str| {
            let real = pose.0.iter().flatten().all(|v| v.is_finite());
            if !real || space.drift(pose) > 1e-6 {
                return Err(format!("{name} isn't at any place of this space"));
            }
            if space.distance(Pose::MIDDLE.at(), pose.at()) > f64::from(a.edge) + 1e-3 {
                return Err(format!("{name} is past the edge"));
            }
            Ok(())
        };
        let numbers = |list: &[f64]| list.iter().all(|v| v.is_finite());
        for (id, m) in &saved.movers {
            sound(&m.pose, id)?;
            if !numbers(&m.velocity) || !numbers(&[m.pitch, m.gone]) || !numbers(&m.steady) {
                return Err(format!("{id} has numbers that aren't"));
            }
        }
        for (id, p) in &saved.props {
            sound(&p.pose, id)?;
            if !numbers(&p.velocity) || !numbers(&p.spin) || !numbers(&[p.carried]) {
                return Err(format!("{id} has numbers that aren't"));
            }
        }
        for (id, g) in &saved.glides {
            sound(&g.from, id)?;
            sound(&g.to, id)?;
        }
        for (id, p) in &saved.props {
            if let Some(prop) = self.props.get_mut(id) {
                prop.velocity = p.velocity;
                prop.spin = p.spin;
                prop.carried = p.carried;
                prop.holder = None;
                self.put(id, p.pose, false);
            }
        }
        for (id, m) in &saved.movers {
            if let Some(mover) = self.movers.get_mut(id) {
                mover.velocity = m.velocity;
                mover.pitch = m.pitch;
                mover.steady = m.steady;
                mover.gone = m.gone;
                mover.holding = m.holding.clone();
                mover.grounded = false;
                if let Some(held) = &m.holding {
                    match self.props.get_mut(&held.prop) {
                        Some(prop) => prop.holder = Some(id.clone()),
                        None => {
                            if let Some(mover) = self.movers.get_mut(id) {
                                mover.holding = None;
                            }
                        }
                    }
                }
                self.put(id, m.pose, false);
            }
        }
        self.glides = (saved.glides.iter())
            .filter(|(id, _)| self.pose(id).is_some())
            .map(|(id, g)| (id.clone(), g.clone()))
            .collect();
        for (id, glide) in self.glides.clone() {
            let share = (glide.gone / glide.seconds.max(1e-9)).min(1.0);
            self.put(&id, space.between(&glide.from, &glide.to, share), false);
        }
        self.begin();
        Ok(())
    }
}
