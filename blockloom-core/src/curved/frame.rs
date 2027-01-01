//! What everyone outside the step gets to see of a scene that fills curved
//! space: blocks, scripts and the picture.

use super::NOT_CURVED;
use super::free::Moves;
use super::kernel::Way;
use super::kernel::volume::{Pose, V3, Volume, angle};
use super::space::{SpaceWorld, turn_of, wide};
use std::collections::{BTreeMap, HashMap};

/// One step's end.
#[derive(Debug, Clone)]
pub struct Frame {
    pub space: Volume,
    /// Everyone that isn't where its Place has it: movers, props, and what was
    /// moved. The rest are where they were typed.
    pub poses: HashMap<String, Pose>,
    pub movers: BTreeMap<String, MoverView>,
    pub props: BTreeMap<String, PropView>,
    /// Who the camera is with, and where it is.
    pub view: Option<(String, Pose)>,
    /// Counts up each time somebody was put somewhere at once, so the picture
    /// doesn't draw them on a way they didn't take.
    pub cuts: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MoverView {
    pub holding: String,
    /// What it would pick up now.
    pub near: String,
    pub speed: f64,
    pub grounded: bool,
    pub gone: f64,
    pub walks: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PropView {
    pub holder: String,
    pub carried: f64,
    pub speed: f64,
}

impl Frame {
    /// The space alone, before anything has moved in it.
    pub fn empty(space: Volume) -> Self {
        Self {
            space,
            poses: HashMap::new(),
            movers: BTreeMap::new(),
            props: BTreeMap::new(),
            view: None,
            cuts: 0,
        }
    }

    pub fn of(world: &SpaceWorld, moved: &HashMap<String, Pose>, cuts: u64) -> Self {
        let speed = |v: V3| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let who = (world.movers().iter()).find(|(_, m)| m.spec.camera);
        Self {
            space: *world.space(),
            poses: moved.clone(),
            movers: (world.movers().iter())
                .map(|(id, m)| {
                    let view = MoverView {
                        holding: m.holding.as_ref().map_or(String::new(), |h| h.prop.clone()),
                        near: if m.holding.is_some() {
                            String::new()
                        } else {
                            world.in_reach(id).unwrap_or_default()
                        },
                        speed: speed(m.velocity),
                        grounded: m.grounded,
                        gone: m.gone,
                        walks: m.spec.moves == Moves::Walk,
                    };
                    (id.clone(), view)
                })
                .collect(),
            props: (world.props().iter())
                .map(|(id, p)| {
                    let view = PropView {
                        holder: p.holder.clone().unwrap_or_default(),
                        carried: p.carried,
                        speed: speed(p.velocity),
                    };
                    (id.clone(), view)
                })
                .collect(),
            view: who.and_then(|(id, _)| Some((id.clone(), world.view(id)?))),
            cuts,
        }
    }

    /// Where an actor is, given what its Transform says.
    pub fn pose(&self, id: &str, position: [f32; 3], rotation: [f32; 3]) -> Pose {
        match self.poses.get(id) {
            Some(pose) => *pose,
            None => self.space.typed(wide(position), turn_of(rotation)),
        }
    }

    /// Where the named actor is, as blocks know it.
    fn named(&self, name: &str) -> Result<Pose, String> {
        crate::sense::read(|s| {
            let id = s.find_id(name)?.to_string();
            let actor = s.actors.get(&id)?;
            Some(self.pose(&id, actor.position, actor.rotation))
        })
        .ok_or_else(|| format!("there's no actor named \"{name}\""))
    }

    /// The straight way from one actor to another, in the first one's own
    /// right, up and ahead.
    pub fn way(&self, from: &str, to: &str) -> Result<(V3, f64), String> {
        let (from, to) = (self.named(from)?, self.named(to)?);
        let log = self.space.way(&from, to.at());
        if log.way == Way::Every {
            return Err("They are at opposite ends of the sphere, so every way is as short".into());
        }
        let [x, y, z] = log.along;
        Ok(([x, y, -z], log.distance))
    }

    /// Metres of the straight way, which is as long whichever one it is.
    pub fn apart(&self, from: &str, to: &str) -> Result<f64, String> {
        let (from, to) = (self.named(from)?, self.named(to)?);
        Ok(self.space.distance(from.at(), to.at()))
    }

    /// Degrees one actor is turned against another, once it is brought
    /// straight to it.
    pub fn turned(&self, a: &str, b: &str) -> Result<f64, String> {
        let (a, b) = (self.named(a)?, self.named(b)?);
        self.space
            .turn_between(&a, &b)
            .map(|q| angle(q).to_degrees())
            .ok_or_else(|| {
                "They are at opposite ends of the sphere, so every way is as short".into()
            })
    }

    /// Degrees between where the front of one actor points and the straight
    /// way from it to another.
    pub fn off(&self, a: &str, b: &str) -> Result<f64, String> {
        let (way, far) = self.way(a, b)?;
        if far < 1e-9 {
            return Ok(0.0);
        }
        Ok((way[2] / far).clamp(-1.0, 1.0).acos().to_degrees())
    }

    pub fn distance(&self, a: [f32; 3], b: [f32; 3]) -> f64 {
        let at = |p: [f32; 3]| self.space.go(wide(p)).at();
        self.space.distance(at(a), at(b))
    }
}

/// The frame of the scene that runs, for blocks.
pub fn read<R>(f: impl FnOnce(&Frame) -> Result<R, String>) -> Result<R, String> {
    let frame = crate::sense::read(|s| s.curved.frame.clone());
    match frame {
        Some(frame) => f(&frame),
        None => Err(if crate::sense::read(|s| s.curved.space.is_some()) {
            "This needs a scene whose whole space curves: set What curves to Space in its Geometry"
                .to_string()
        } else {
            NOT_CURVED.to_string()
        }),
    }
}
