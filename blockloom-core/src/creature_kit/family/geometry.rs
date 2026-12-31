//! All coordinates are actor centres in the native planar frame, positive Y up.
use super::*;
use crate::creature_kit::Function;
use glam::Vec2;
use std::collections::BTreeMap;

pub const FLOOR: f32 = -166.;
pub const STROKE: f32 = 80.;
pub const HOLD: f32 = 40.;
pub const RADIUS: f32 = 12.;
pub const LAP: f32 = 8.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    pub centre: Vec2,
    pub pulse: Vec2,
    pub reach: bool,
}
impl Motion {
    pub fn at(self, beat: f32, extension: f32) -> Vec2 {
        self.centre + self.pulse * beat + Vec2::Y * if self.reach { extension } else { 0. }
    }
    fn bounds(self, size: Vec2, max: f32) -> (Vec2, Vec2) {
        let half = size * 0.5;
        let delta = if self.reach { max } else { 0. };
        (
            self.centre - half + self.pulse.min(Vec2::ZERO),
            self.centre + half + self.pulse.max(Vec2::ZERO) + Vec2::Y * delta,
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub part: u32,
    pub path: String,
    pub name: String,
    pub socket: Option<String>,
    pub function: Function,
    pub motion: Motion,
    pub size: Vec2,
    pub depth: i32,
    pub color: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct Block {
    pub name: &'static str,
    pub centre: Vec2,
    pub size: Vec2,
}

#[derive(Debug, Clone)]
pub struct Layout {
    pub pieces: Vec<Piece>,
    pub walls: Vec<Block>,
    pub origin: Vec2,
    pub range: f32,
}

fn path(id: u32) -> String {
    format!("part/{id}")
}
fn size(p: &Part) -> Vec2 {
    Vec2::new(p.width.into(), p.height.into())
}

fn mount(p: &Part, host: &Part, motion: Motion) -> Result<Motion, String> {
    let issue = |reason: &str| format!("{} on {}: {reason}", p.name, host.name);
    let a = size(host);
    let b = size(p);
    if p.socket == Socket::Front {
        if a.x < b.x + 2. * (p.offset as f32).abs() || a.y < b.y {
            return Err(issue("shrink the eye or move it inside the face"));
        }
        return Ok(Motion {
            centre: motion.centre + Vec2::X * p.offset as f32,
            ..motion
        });
    }
    let normal = match p.socket {
        Socket::Left => -Vec2::X,
        Socket::Right => Vec2::X,
        Socket::Top => Vec2::Y,
        Socket::Bottom => -Vec2::Y,
        Socket::Front => unreachable!(),
    };
    let tangent = Vec2::new(normal.y.abs(), normal.x.abs());
    let span = (a + b) * 0.5;
    let sideways = p.offset as f32;
    if span.dot(tangent) - sideways.abs() < 12. {
        return Err(issue(
            "keep at least 12 px across the joint or reduce offset",
        ));
    }
    let travel = match p.joint {
        Joint::Fixed => 0.,
        Joint::Pulse => f32::from(p.pulse),
        Joint::Reach => STROKE,
    };
    if a.min(b).dot(normal.abs()) < LAP + travel + 2. {
        return Err(issue("lengthen both links to keep an 8 px moving seam"));
    }
    if p.joint == Joint::Reach && (motion.pulse != Vec2::ZERO || b.x + 2. * sideways.abs() > a.x) {
        return Err(issue(
            "use a stationary parent wide enough for the retracted grip",
        ));
    }
    Ok(Motion {
        centre: motion.centre
            + normal * (span.dot(normal.abs()) - LAP - travel)
            + tangent * sideways,
        pulse: motion.pulse
            + if p.joint == Joint::Pulse {
                normal * travel
            } else {
                Vec2::ZERO
            },
        reach: p.joint == Joint::Reach,
    })
}

// Inlays follow the local face. Handedness changes the outward point, never the part ID.
fn paint(p: &Part, main: &Piece, out: &mut Vec<Piece>) {
    let mut panel = |tag: &str, offset: Vec2, extent: Vec2, ink: &'static str, z: i32| {
        out.push(Piece {
            part: p.id,
            path: format!("{}/{}", main.path, tag),
            name: format!("{} / {tag}", p.name),
            socket: Some(main.path.clone()),
            function: Function::Mark,
            motion: Motion {
                centre: main.motion.centre + offset,
                ..main.motion
            },
            size: extent,
            depth: main.depth + z,
            color: ink,
        });
    };
    let v = Vec2::new;
    let s = main.size;
    if p.role == Role::Eye {
        panel("lens", Vec2::ZERO, s * 0.84, "#fff9ce", 1);
        panel("pupil", s * 0.08, s * 0.48, "#172644", 2);
        panel("glint", s * 0.18, s * 0.16, "#ffffff", 3);
        return;
    }
    let edge = s.y.min(40.) * 0.1;
    panel(
        "rim",
        v(0., (s.y - edge) * 0.5),
        v(s.x, edge),
        if p.role == Role::Grip {
            "#ffdb72"
        } else {
            "#65cbbd"
        },
        1,
    );
    // A grip carries its inlay on the exposed sleeve, below the contact lip.
    let (centre, s) = if p.role == Role::Grip {
        (v(0., s.y * 0.5 - 16.), v(s.x.min(40.), 28.))
    } else {
        (Vec2::ZERO, s)
    };
    let gold = "#ffe674";
    match p.pattern {
        Pattern::Plain => {}
        Pattern::Band => panel("band", centre, s * v(0.6, 0.21), gold, 2),
        Pattern::Twin => {
            for (label, y) in [("first", 0.17), ("second", -0.17)] {
                panel(label, centre + v(0., s.y * y), s * v(0.58, 0.16), gold, 2)
            }
        }
        Pattern::Chevron => {
            let sign = if p.socket == Socket::Left { -1. } else { 1. };
            for (tag, x, y) in [
                ("upper", -0.08, 0.2),
                ("point", 0.08, 0.),
                ("lower", -0.08, -0.2),
            ] {
                panel(tag, centre + s * v(sign * x, y), s * v(0.23, 0.23), gold, 2)
            }
        }
    }
}

impl Family {
    /// Build the graph even when the habitat later turns down a proposal.
    pub fn layout(&self) -> Result<Layout, String> {
        self.validate_structure()?;
        let mut pieces = vec![];
        let mut poses = BTreeMap::new();
        let mut origin = Vec2::ZERO;
        let mut eye = None;
        while poses.len() < self.parts.len() {
            let count = poses.len();
            for p in &self.parts {
                if poses.contains_key(&p.id) {
                    continue;
                }
                let motion = if let Some(id) = p.parent {
                    let Some(&at) = poses.get(&id) else { continue };
                    mount(p, self.part(id).unwrap(), at)?
                } else {
                    Motion {
                        centre: Vec2::new(0., FLOOR + size(p).y * 0.5),
                        ..Default::default()
                    }
                };
                let (function, depth) = match p.role {
                    Role::Anchor => (Function::Support, 20),
                    Role::Plate => (Function::Body, 30),
                    Role::Grip => {
                        origin = motion.centre + Vec2::Y * (size(p).y * 0.5 + RADIUS - 1.);
                        (Function::Contact, 10)
                    }
                    Role::Eye => {
                        eye = Some(motion);
                        (Function::Eye, 50)
                    }
                };
                let main = Piece {
                    part: p.id,
                    path: path(p.id),
                    name: p.name.clone(),
                    socket: p.parent.map(path),
                    function,
                    motion,
                    size: size(p),
                    depth,
                    color: p.ink.color(),
                };
                paint(p, &main, &mut pieces);
                pieces.push(main);
                poses.insert(p.id, motion);
            }
            if count == poses.len() {
                return Err("Unresolved joint: reconnect the socket".into());
            }
        }
        // Depth is independent from part order. Keep each inlay above its host.
        pieces.sort_by_key(|p| (p.depth, p.part));
        let mut walls = vec![];
        let mut range = 0.;
        if self.action != Action::Display {
            let eye = eye.unwrap();
            for shift in [0., 6.] {
                let target = origin + Vec2::Y * (self.habitat.target as f32 + shift);
                for beat in [0., 1.] {
                    range = f32::max(
                        range,
                        eye.at(beat, 0.).extend(50.).distance(target.extend(70.)),
                    );
                }
            }
            let opening = origin + Vec2::new(self.habitat.shift as f32, STROKE - 8.);
            for (label, sign) in [("West arch", -1.), ("East arch", 1.)] {
                walls.push(Block {
                    name: label,
                    centre: opening + Vec2::X * sign * (self.habitat.gap as f32 + 61.),
                    size: Vec2::new(122., 12.),
                });
            }
        }
        Ok(Layout {
            pieces,
            walls,
            origin,
            range,
        })
    }

    pub fn qualify(&self) -> Result<Layout, String> {
        let layout = self.layout()?;
        if layout.range > f32::from(self.range) {
            return Err(format!(
                "Target is {:.1} px from the eye: increase range or move the eye",
                layout.range
            ));
        }
        let max = if self.action == Action::Store {
            HOLD
        } else {
            STROKE
        };
        for p in &layout.pieces {
            let (lo, hi) = p.motion.bounds(p.size, max);
            if lo.y < FLOOR || hi.y > 190. || lo.x < -320. || hi.x > 320. {
                return Err(format!(
                    "{} leaves the stage: shorten the part or change sockets",
                    p.name
                ));
            }
            for wall in &layout.walls {
                if overlaps(lo, hi, *wall) {
                    return Err(format!(
                        "{} strikes {} during extension: widen the gap or narrow the part",
                        p.name, wall.name
                    ));
                }
            }
        }
        self.clear_joints(&layout, max)?;
        if self.action != Action::Display {
            let lo = layout.origin - Vec2::splat(RADIUS);
            let hi = layout.origin + Vec2::splat(RADIUS) + Vec2::Y * max;
            if hi.y > 190. {
                return Err("Receiver outside stage: shorten the trunk".into());
            }
            for wall in &layout.walls {
                if overlaps(lo, hi, *wall) {
                    return Err(format!(
                        "Carried item strikes {}: widen or centre the opening",
                        wall.name
                    ));
                }
            }
            for p in &layout.pieces {
                if !p.motion.reach && p.function != Function::Mark {
                    let (a, b) = p.motion.bounds(p.size, max);
                    if lo.cmple(b).all() && hi.cmpge(a).all() {
                        return Err(format!(
                            "{} crosses the item's path: move its socket",
                            p.name
                        ));
                    }
                }
            }
        }
        Ok(layout)
    }

    fn clear_joints(&self, layout: &Layout, max: f32) -> Result<(), String> {
        for (i, a) in layout.pieces.iter().enumerate() {
            for b in &layout.pieces[..i] {
                if a.part == b.part {
                    continue;
                }
                let pa = self.part(a.part).unwrap();
                let pb = self.part(b.part).unwrap();
                let mark = |p: &Piece| p.function == Function::Mark;
                let eye = |p: &Part| p.role == Role::Eye;
                if mark(a) || mark(b) {
                    if a.motion.reach || b.motion.reach {
                        continue;
                    }
                    // Only foreground eyes may cover a painted face.
                    if !((eye(pa) && !mark(a) && mark(b)) || (eye(pb) && !mark(b) && mark(a))) {
                        continue;
                    }
                } else if pa.parent == Some(pb.id)
                    || pb.parent == Some(pa.id)
                    || (eye(pa) && pb.role == Role::Grip)
                    || (eye(pb) && pa.role == Role::Grip)
                {
                    continue;
                }
                if intersect(a, b, max) {
                    return Err(format!(
                        "{} overlaps {}: separate these sockets or shorten their travel",
                        a.name, b.name
                    ));
                }
            }
        }
        Ok(())
    }
}

// Relative coordinates remove inherited motion. The reach interval is independent of pulse.
fn intersect(a: &Piece, b: &Piece, max: f32) -> bool {
    let half = (a.size + b.size) * 0.5;
    let travel = |p: &Piece| if p.motion.reach { max } else { 0. };
    let low = -half - Vec2::Y * travel(a);
    let high = half + Vec2::Y * travel(b);
    let delta = a.motion.pulse - b.motion.pulse;
    let start = a.motion.centre - b.motion.centre;
    let (mut enter, mut exit) = (0.0_f32, 1.0_f32);
    for i in 0..2 {
        if delta[i] == 0. {
            if start[i] <= low[i] || start[i] >= high[i] {
                return false;
            }
        } else {
            let u = (low[i] - start[i]) / delta[i];
            let v = (high[i] - start[i]) / delta[i];
            enter = enter.max(u.min(v));
            exit = exit.min(u.max(v));
        }
    }
    enter < exit
}

fn overlaps(lo: Vec2, hi: Vec2, b: Block) -> bool {
    let half = b.size * 0.5;
    lo.cmple(b.centre + half).all() && hi.cmpge(b.centre - half).all()
}
