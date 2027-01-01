//! Looking about and arranging things in curved space, in the editor.
//!
//! The editor's eye is a pose in the space, steered as anywhere else in it.
//! What is selected, its handles and the pointer's ray are all worked out
//! about that eye: there every place is its true distance and direction from
//! it, which is just where it shows.

use bevy::prelude::*;
use blockloom_core::curved::Geometry;
use blockloom_core::curved::kernel::Way;
use blockloom_core::curved::kernel::volume::{Core, Pose, Ray, Shape, V3, V4, Volume, about};
use blockloom_core::curved::space::{SpaceWorld, look_of};
use blockloom_core::scene::{Camera, Visual};

/// How far up or down the editor's eye may look.
const STEEP: f64 = 1.54;

/// An eye at one typed place that looks at another, level.
pub(crate) fn looking(world: &SpaceWorld, from: [f32; 3], at: [f32; 3]) -> Pose {
    let space = world.space();
    let here = space.go(from.map(f64::from));
    face(space, &here, space.way(&here, world.point(at)).along)
}

/// Turned to look along one of its own directions, with its head up.
pub(crate) fn face(space: &Volume, here: &Pose, ahead: V3) -> Pose {
    let ahead = Vec3::from_array(ahead.map(|v| v as f32)).normalize_or(Vec3::NEG_Z);
    let up = space.up(here).unwrap_or([0.0, 1.0, 0.0]);
    let up = Vec3::from_array(up.map(|v| v as f32));
    let up = if up.cross(ahead).length() < 1e-3 {
        Vec3::X
    } else {
        up
    };
    let turn = Transform::IDENTITY.looking_to(ahead, up).rotation;
    space.tidy(&space.times(here, &Pose::turned(turn.to_array().map(f64::from))))
}

/// Looks further right and up, and brings the head upright on the way.
pub(crate) fn look(space: &Volume, eye: &Pose, right: f64, up: f64) -> Pose {
    let over = space.up(eye).unwrap_or([0.0, 1.0, 0.0]);
    let eye = space.times(eye, &Pose::turned(about(over, -right)));
    let over = space.up(&eye).unwrap_or([0.0, 1.0, 0.0]);
    let pitch = (-over[2]).clamp(-1.0, 1.0).asin();
    let by = (pitch + up).clamp(-STEEP, STEEP) - pitch;
    let eye = space.times(&eye, &Pose::turned(about([1.0, 0.0, 0.0], by)));
    // What lean there is goes, without a jump.
    let over = space.up(&eye).unwrap_or([0.0, 1.0, 0.0]);
    let lean = over[0].atan2(over[1]);
    let steady = over[0].hypot(over[1]) > 0.02;
    let by = if steady {
        -lean.clamp(-0.08, 0.08)
    } else {
        0.0
    };
    space.tidy(&space.times(&eye, &Pose::turned(about([0.0, 0.0, 1.0], by))))
}

/// An editor's eye in the space of one scene.
#[derive(Clone)]
pub(crate) struct Bent {
    pub eye: Pose,
    /// Which space it is, so that another one is noticed.
    of: Geometry,
    space: Volume,
}

fn wide(v: Vec3) -> V3 {
    v.to_array().map(f64::from)
}

fn type_out(space: &Volume, pose: &Pose) -> (Vec3, Quat) {
    let (at, turn) = space.type_out(pose);
    (
        Vec3::from_array(at.map(|v| v as f32)),
        Quat::from_array(turn.map(|v| v as f32)).normalize(),
    )
}

fn pose_at(space: &Volume, at: &Transform) -> Pose {
    space.typed(wide(at.translation), at.rotation.to_array().map(f64::from))
}

impl Bent {
    /// Follows the scene into its space, out of it, or into another one.
    pub fn keep(was: Option<Self>, world: Option<&SpaceWorld>, camera: &Camera) -> Option<Self> {
        let world = world?;
        let of = world.geometry;
        let space = *world.space();
        let eye = match was {
            Some(was) if was.of == of => return Some(was),
            // The same typed spot, as far as the new space has one.
            Some(was) => {
                let (at, turn) = was.space.type_out(&was.eye);
                let far = (at[0] * at[0] + at[1] * at[1] + at[2] * at[2]).sqrt();
                let most = f64::from(of.edge).min(far.max(1e-9));
                space.typed(at.map(|v| v / far.max(1e-9) * most), turn)
            }
            None => looking(world, camera.position, camera.look_at),
        };
        Some(Self { eye, of, space })
    }

    pub fn space(&self) -> &Volume {
        &self.space
    }

    /// Goes along its own directions.
    pub fn fly(&mut self, along: V3) {
        let space = &self.space;
        let to = space.travel(&self.eye, along);
        let far = |p: &Pose| space.distance(p.at(), Pose::MIDDLE.at());
        let edge = f64::from(self.of.edge) * 1.25 + 2.0;
        let most = if space.sign() < 0.0 {
            7.5 * space.radius()
        } else {
            f64::INFINITY
        };
        if far(&to) <= edge.min(most) || far(&to) <= far(&self.eye) {
            self.eye = space.tidy(&to);
        }
    }

    pub fn look(&mut self, right: f64, up: f64) {
        self.eye = look(&self.space, &self.eye, right, up);
    }

    /// Round something `far` metres ahead.
    pub fn orbit(&mut self, far: f64, right: f64, up: f64) {
        let pivot = self.space.travel(&self.eye, [0.0, 0.0, -far]);
        let turned = look(&self.space, &pivot, right, up);
        self.eye = self
            .space
            .tidy(&self.space.travel(&turned, [0.0, 0.0, far]));
    }

    /// Faces a typed place from `far` metres away.
    pub fn frame(&mut self, at: &Transform, far: f64) {
        let to = pose_at(&self.space, at).at();
        let way = self.space.way(&self.eye, to);
        if way.distance < 1e-6 {
            self.fly([0.0, 0.0, far]);
            return;
        }
        let eye = face(&self.space, &self.eye, way.along);
        self.eye = self
            .space
            .tidy(&self.space.travel(&eye, [0.0, 0.0, far - way.distance]));
    }

    /// What an author typed, as it is about the eye.
    pub fn about(&self, at: &Transform) -> Transform {
        let seen = (self.space).times(&self.space.back(&self.eye), &pose_at(&self.space, at));
        let (translation, rotation) = type_out(&self.space, &seen);
        Transform {
            translation,
            rotation,
            scale: at.scale,
        }
    }

    /// What to type for something that is somewhere about the eye.
    pub fn typed(&self, at: &Transform) -> Transform {
        let there = self.space.times(&self.eye, &pose_at(&self.space, at));
        let (translation, rotation) = type_out(&self.space, &there);
        Transform {
            translation,
            rotation,
            scale: at.scale,
        }
    }

    /// The scene's own right, up and back where something typed stands, as
    /// they are about the eye.
    pub fn axes(&self, at: &Transform) -> Quat {
        self.about(&Transform {
            rotation: Quat::IDENTITY,
            ..*at
        })
        .rotation
    }

    /// Where a point of something typed shows.
    fn show(&self, on: &Pose, local: V4) -> Vec3 {
        let p = self.space.back(&self.eye).of(on.of(local));
        Vec3::from_array(self.space.log(p).along.map(|v| v as f32))
    }

    /// How far along a ray from the eye the look of something typed is.
    pub fn hit(&self, visual: Option<&Visual>, at: &Transform, ahead: Vec3) -> Option<f32> {
        let look = look_of(visual, at.scale.to_array()).unwrap_or(Shape::ball(0.25));
        let ray = Ray::of(&self.eye, wide(ahead));
        let reach = f64::from(self.of.sight);
        (ray.meets(&self.space, &look, &pose_at(&self.space, at), reach)
            .first())
        .map(|met| met.distance as f32)
    }

    /// The edges of something typed, as they show. They are straight lines of
    /// the space, so they are cut small to be drawn about the eye.
    pub fn outline(&self, visual: Option<&Visual>, at: &Transform) -> Vec<Vec<Vec3>> {
        const CUT: usize = 16;
        let on = pose_at(&self.space, at);
        let look = look_of(visual, at.scale.to_array()).unwrap_or(Shape::ball(0.25));
        let r = self.space.radius();
        let line = |a: [f64; 3], b: [f64; 3]| {
            (0..=CUT)
                .map(|i| {
                    let t = i as f64 / CUT as f64;
                    let p: V3 = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * t);
                    self.show(&on, self.space.settle([p[0], p[1], p[2], 1.0]))
                })
                .collect::<Vec<_>>()
        };
        match look.core {
            Core::Block(half) => {
                let k = half.map(|h| self.space.tn(h / r));
                let mut out = Vec::new();
                for axis in 0..3 {
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    for (su, sv) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                        let mut a = [0.0; 3];
                        (a[axis], a[u], a[v]) = (-k[axis], su * k[u], sv * k[v]);
                        let mut b = a;
                        b[axis] = k[axis];
                        out.push(line(a, b));
                    }
                }
                out
            }
            core => {
                let ends = match core {
                    Core::Line(h) => vec![-h, h],
                    _ => vec![0.0],
                };
                let mut out = Vec::new();
                for y in ends {
                    for axis in 0..3 {
                        let ring = (0..=32)
                            .map(|i| {
                                let (s, c) =
                                    (std::f64::consts::TAU * f64::from(i) / 32.0).sin_cos();
                                let mut d = [0.0; 3];
                                d[(axis + 1) % 3] = c * look.skin;
                                d[(axis + 2) % 3] = s * look.skin;
                                let p = self
                                    .space
                                    .times(&self.space.go([0.0, y, 0.0]), &self.space.go(d));
                                self.show(&on, p.at())
                            })
                            .collect();
                        out.push(ring);
                    }
                }
                out
            }
        }
    }

    /// The flat sheet through the scene's middle that its up stands on, as
    /// straight lines square to one through the middle.
    pub fn sheet(&self, step: f64) -> Vec<Vec<Vec3>> {
        let reach = f64::from(self.of.edge)
            .min(self.space.radius() * 2.2)
            .min(60.0);
        let step = step.max(reach / 16.0);
        let count = (reach / step).floor() as i32;
        let mut out = Vec::new();
        for turned in [false, true] {
            for i in -count..=count {
                let far = f64::from(i) * step;
                let (along, over) = if turned {
                    ([0.0, 0.0, far], [1.0, 0.0, 0.0])
                } else {
                    ([far, 0.0, 0.0], [0.0, 0.0, 1.0])
                };
                let on = self.space.go(along);
                let line = (-24..=24)
                    .map(|j| {
                        let d = f64::from(j) / 24.0 * reach;
                        let p = self.space.travel(&on, over.map(|v: f64| v * d));
                        self.show(&p, [0.0, 0.0, 0.0, 1.0])
                    })
                    .collect();
                out.push(line);
            }
        }
        out
    }

    /// The straight way between two typed places, as it shows, and how long it
    /// is. Nothing where every way is as short.
    pub fn way(&self, a: &Transform, b: &Transform) -> Option<(Vec<Vec3>, f32)> {
        let (a, b) = (pose_at(&self.space, a), pose_at(&self.space, b));
        let way = self.space.way(&a, b.at());
        if way.way == Way::Every {
            return None;
        }
        let line = (0..=32)
            .map(|i| {
                let t = f64::from(i) / 32.0;
                let p = self.space.travel(&a, way.along.map(|v| v * t));
                self.show(&p, [0.0, 0.0, 0.0, 1.0])
            })
            .collect();
        Some((line, way.distance as f32))
    }
}
