//! Where the cameras stood, how big it all is and which way is up, as far as
//! marks and rulers can say. Pictures that fit each other say nothing about
//! size: a doll's house and a house make the same photos. So size only comes
//! from a length somebody measured, and it takes a second one to trust it.

use crate::camera::{Frame, Lens, Pose, about, arc};
use crate::spec::{Capture, Level, SizeFrom};
use glam::{DQuat, DVec2, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a claim about a capture rests on. These are not grades of one score:
/// each is another reason to use it or not.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum Standing {
    /// Nobody saw it.
    #[default]
    Unseen,
    /// What was seen doesn't agree.
    Conflicted,
    /// Seen, but too little of it to go by.
    Thin,
    /// Seen well enough for what it says, where it says it.
    Seen,
    /// Its author's word.
    Authored,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    pub standing: Standing,
    pub why: String,
}

impl Claim {
    fn new(standing: Standing, why: impl Into<String>) -> Self {
        Self {
            standing,
            why: why.into(),
        }
    }

    /// Whether anything may be built on it.
    pub fn holds(&self) -> bool {
        matches!(self.standing, Standing::Seen | Standing::Authored)
    }
}

/// A mark in the world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarkAt {
    pub id: String,
    pub at: DVec3,
    /// How far off it may be, in metres.
    pub off: f64,
    /// Shots that agree on it, and ones that don't.
    pub agree: u32,
    pub astray: Vec<String>,
    /// The widest angle it was seen across, in degrees.
    pub angle: f64,
    pub standing: Standing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RulerSaid {
    pub id: String,
    /// What the tape said, and what the capture says.
    pub metres: f64,
    pub measured: f64,
    pub off: f64,
    pub check: bool,
    pub fits: bool,
}

/// Everything that is known about how a capture lies in the world.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Calibration {
    pub frame: Frame,
    /// Shots with a pose, in the world.
    pub poses: BTreeMap<String, Pose>,
    pub waiting: Vec<String>,
    pub marks: Vec<MarkAt>,
    pub rulers: Vec<RulerSaid>,
    pub size: Claim,
    pub up: Claim,
    /// How far marks land from where they were seen, in pixels.
    pub pixels: f64,
}

/// A look from somewhere at a mark.
#[derive(Clone, Copy)]
struct Look<'a> {
    lens: &'a Lens,
    pose: Pose,
    px: DVec2,
}

impl Look<'_> {
    fn ray(&self) -> Option<DVec3> {
        Some(self.pose.turn * self.lens.ray(self.px)?.normalize())
    }

    fn miss(&self, p: DVec3) -> Option<DVec2> {
        Some(self.lens.see(self.pose.within(p))? - self.px)
    }
}

/// How well a mark is clicked, in pixels.
const CLICK: f64 = 1.0;
/// Farther than this from where it should be, a click is of something else.
const ASTRAY: f64 = 6.0;

/// Where two looks pass each other closest.
fn between(a: &Look, b: &Look) -> Option<DVec3> {
    let (u, v) = (a.ray()?, b.ray()?);
    let (w, d) = (a.pose.at - b.pose.at, u.dot(v));
    let deep = 1.0 - d * d;
    if deep < 1e-9 {
        return None;
    }
    let s = (d * v.dot(w) - u.dot(w)) / deep;
    let t = (v.dot(w) - d * u.dot(w)) / deep;
    if s <= 0.0 || t <= 0.0 {
        return None;
    }
    Some((a.pose.at + u * s + b.pose.at + v * t) / 2.0)
}

/// Solves `m x = v` for a matrix that is the same across its middle.
fn solve(mut m: Vec<f64>, mut v: Vec<f64>) -> Option<Vec<f64>> {
    let n = v.len();
    for i in 0..n {
        for j in 0..=i {
            let mut sum = m[i * n + j];
            for k in 0..j {
                sum -= m[i * n + k] * m[j * n + k];
            }
            if i == j {
                if sum <= 0.0 || !sum.is_finite() {
                    return None;
                }
                m[i * n + i] = sum.sqrt();
            } else {
                m[i * n + j] = sum / m[j * n + j];
            }
        }
    }
    for i in 0..n {
        for k in 0..i {
            v[i] -= m[i * n + k] * v[k];
        }
        v[i] /= m[i * n + i];
    }
    for i in (0..n).rev() {
        for k in i + 1..n {
            v[i] -= m[k * n + i] * v[k];
        }
        v[i] /= m[i * n + i];
    }
    Some(v)
}

/// How much one that is far off counts for.
fn soft(miss: f64) -> f64 {
    let limit = 2.0 * CLICK;
    if miss <= limit { 1.0 } else { limit / miss }
}

/// Moves a spot to where the looks at it fit best. Answers how sure that is,
/// as the longest way it could still be off by a click.
fn settle(looks: &[Look], mut p: DVec3) -> Option<(DVec3, f64)> {
    let step = 1e-5
        * looks
            .iter()
            .map(|l| l.pose.at.distance(p))
            .fold(1e-3, f64::max);
    let mut m = [0.0; 9];
    for _ in 0..25 {
        m = [0.0; 9];
        let mut v = [0.0; 3];
        for look in looks {
            let miss = look.miss(p)?;
            let weight = soft(miss.length());
            let slope = [DVec3::X, DVec3::Y, DVec3::Z]
                .map(|axis| Some((look.miss(p + axis * step)? - miss) / step));
            let slope = [slope[0]?, slope[1]?, slope[2]?];
            for i in 0..3 {
                v[i] -= weight * slope[i].dot(miss);
                for j in 0..3 {
                    m[i * 3 + j] += weight * slope[i].dot(slope[j]);
                }
            }
        }
        let mut tied = m;
        for i in 0..3 {
            tied[i * 4] *= 1.0 + 1e-9;
        }
        let by = DVec3::from_slice(&solve(tied.to_vec(), v.to_vec())?);
        p += by;
        if by.length() < step * 1e-4 {
            break;
        }
    }
    // The inverse says how far a click moves it, along each axis.
    let mut off = 0.0;
    for i in 0..3 {
        let mut unit = vec![0.0; 3];
        unit[i] = 1.0;
        off += solve(m.to_vec(), unit)?[i];
    }
    Some((p, CLICK * off.sqrt()))
}

/// A mark from every look at it: the spot most of them agree on.
fn find(looks: &[(String, Look)]) -> Option<(DVec3, f64, Vec<usize>)> {
    let mut best: Option<(usize, f64, DVec3, Vec<usize>)> = None;
    for a in 0..looks.len() {
        for b in a + 1..looks.len() {
            let Some(p) = between(&looks[a].1, &looks[b].1) else {
                continue;
            };
            let near = |l: &Look| l.miss(p).map_or(f64::INFINITY, |m| m.length());
            let miss: Vec<f64> = looks.iter().map(|l| near(&l.1)).collect();
            let agree: Vec<usize> = (0..looks.len()).filter(|i| miss[*i] < ASTRAY).collect();
            let sum: f64 = agree.iter().map(|i| miss[*i]).sum();
            let better = best
                .as_ref()
                .is_none_or(|(n, s, ..)| agree.len() > *n || agree.len() == *n && sum < *s);
            if agree.len() >= 2 && better {
                best = Some((agree.len(), sum, p, agree));
            }
        }
    }
    let (.., p, agree) = best?;
    let own: Vec<Look> = agree.iter().map(|i| looks[*i].1).collect();
    let (p, off) = settle(&own, p)?;
    Some((p, off, agree))
}

/// The widest angle between any two looks at a spot, in degrees.
fn widest(looks: &[Look], p: DVec3) -> f64 {
    let ways: Vec<DVec3> = looks.iter().map(|l| (l.pose.at - p).normalize()).collect();
    let mut least = 1.0f64;
    for (n, a) in ways.iter().enumerate() {
        for b in &ways[n + 1..] {
            least = least.min(a.dot(*b));
        }
    }
    libm::acos(least.clamp(-1.0, 1.0)).to_degrees()
}

/// Less than this between the looks, and how far away it is is a guess.
const NARROW: f64 = 3.0;

/// Every mark that two shots or more agree on, in the capture's own space.
fn marks(capture: &Capture, poses: &BTreeMap<String, Pose>) -> Vec<MarkAt> {
    let mut out = Vec::new();
    for mark in &capture.marks {
        let looks: Vec<(String, Look)> = mark
            .seen
            .iter()
            .filter_map(|(shot, px)| {
                let pose = *poses.get(shot)?;
                let lens = capture.lens(&capture.shot(shot)?.lens)?;
                let px = DVec2::from(*px);
                Some((shot.clone(), Look { lens, pose, px }))
            })
            .collect();
        let Some((at, off, agree)) = find(&looks) else {
            continue;
        };
        let own: Vec<Look> = agree.iter().map(|i| looks[*i].1).collect();
        let angle = widest(&own, at);
        let astray: Vec<String> = (0..looks.len())
            .filter(|i| !agree.contains(i))
            .map(|i| looks[i].0.clone())
            .collect();
        let standing = if astray.len() * 2 > agree.len() {
            Standing::Conflicted
        } else if angle < NARROW {
            Standing::Thin
        } else {
            Standing::Seen
        };
        out.push(MarkAt {
            id: mark.id.clone(),
            at,
            off,
            agree: agree.len() as u32,
            astray,
            angle,
            standing,
        });
    }
    out
}

fn turned(turn: DQuat, by: DVec3) -> DQuat {
    let angle = by.length();
    if angle < 1e-15 {
        return turn;
    }
    (about(by / angle, angle) * turn).normalize()
}

/// Turns and moves one camera until known spots land where they were seen.
fn seat(looks: &[(DVec3, Look)], mut pose: Pose, hold: Option<(Pose, f64, f64)>) -> Option<Pose> {
    let cost = |pose: Pose| -> f64 {
        looks
            .iter()
            .map(|(p, l)| {
                let miss = Look { pose, ..*l }.miss(*p).map_or(1e4, |m| m.length());
                let limit = 2.0 * CLICK;
                if miss < limit {
                    miss * miss
                } else {
                    limit * (2.0 * miss - limit)
                }
            })
            .sum()
    };
    let moved = |pose: Pose, by: &[f64]| Pose {
        at: pose.at + DVec3::from_slice(&by[..3]),
        turn: turned(pose.turn, DVec3::from_slice(&by[3..6])),
    };
    let (mut damp, mut now) = (1e-3, cost(pose));
    for _ in 0..60 {
        let mut m = vec![0.0; 36];
        let mut v = vec![0.0; 6];
        for (p, look) in looks {
            let Some(miss) = (Look { pose, ..*look }).miss(*p) else {
                continue;
            };
            let far = pose.at.distance(*p).max(1e-3);
            let mut slope = [DVec2::ZERO; 6];
            for (k, slope) in slope.iter_mut().enumerate() {
                let step = if k < 3 { far * 1e-6 } else { 1e-6 };
                let mut by = [0.0; 6];
                by[k] = step;
                let there = Look {
                    pose: moved(pose, &by),
                    ..*look
                };
                *slope = (there.miss(*p)? - miss) / step;
            }
            let weight = soft(miss.length());
            for i in 0..6 {
                v[i] -= weight * slope[i].dot(miss);
                for j in 0..6 {
                    m[i * 6 + j] += weight * slope[i].dot(slope[j]);
                }
            }
        }
        if let Some((home, metres, angle)) = hold {
            for i in 0..3 {
                let w = 1.0 / (metres * metres);
                m[i * 7] += w;
                v[i] -= w * (pose.at - home.at)[i];
                m[(i + 3) * 7] += 1.0 / (angle * angle);
            }
        }
        for i in 0..6 {
            m[i * 7] *= 1.0 + damp;
        }
        let by = solve(m, v)?;
        let next = moved(pose, &by);
        let then = cost(next);
        if then < now {
            let small = (now - then) < 1e-12 * (1.0 + now);
            (pose, now, damp) = (next, then, (damp * 0.3).max(1e-12));
            if small {
                break;
            }
        } else {
            damp *= 10.0;
            if damp > 1e8 {
                break;
            }
        }
    }
    Some(pose)
}

/// Fewest known marks that a photo without a pose is placed by. With fewer,
/// other places explain it as well.
pub const TO_PLACE: usize = 6;

/// Finds where a shot was taken from, by marks that others already settled.
fn place(looks: &[(DVec3, Look)]) -> Option<(Pose, f64)> {
    if looks.len() < TO_PLACE {
        return None;
    }
    let middle = looks.iter().map(|(p, _)| *p).sum::<DVec3>() / looks.len() as f64;
    let wide = looks
        .iter()
        .map(|(p, _)| p.distance(middle))
        .fold(0.0, f64::max);
    if wide < 1e-6 {
        return None;
    }
    // From all round and several distances: the rest of the way is downhill.
    let mut best: Option<(f64, Pose)> = None;
    for ring in 0..3 {
        let tilt = [-0.5, 0.2, 0.9][ring];
        for n in 0..12 {
            let angle = std::f64::consts::TAU * n as f64 / 12.0;
            let way = DVec3::new(
                libm::cos(angle) * libm::cos(tilt),
                libm::sin(tilt),
                libm::sin(angle) * libm::cos(tilt),
            );
            let start = Pose::looking(middle + way * wide * 2.5, middle);
            let Some(pose) = seat(looks, start, None) else {
                continue;
            };
            let miss = |(p, l): &(DVec3, Look)| {
                Look { pose, ..*l }
                    .miss(*p)
                    .map_or(1e4, |m| m.length_squared())
            };
            let cost: f64 = looks.iter().map(miss).sum();
            if best.as_ref().is_none_or(|(c, _)| cost < *c) {
                best = Some((cost, pose));
            }
        }
    }
    let (cost, pose) = best?;
    Some((pose, (cost / looks.len() as f64).sqrt()))
}

/// Works out how a capture lies in the world.
pub fn calibrate(capture: &Capture) -> Calibration {
    let mut poses: BTreeMap<String, Pose> = capture
        .shots
        .iter()
        .filter(|s| !s.off)
        .filter_map(|s| Some((s.id.clone(), s.pose?)))
        .collect();
    let mut known = marks(capture, &poses);
    // Shots nobody placed, one after the other, by marks the rest settled.
    let mut waiting = Vec::new();
    for shot in capture.shots.iter().filter(|s| !s.off && s.pose.is_none()) {
        let looks: Vec<(DVec3, Look)> = known
            .iter()
            .filter(|m| m.standing == Standing::Seen)
            .filter_map(|m| {
                let seen = &capture.mark(&m.id)?.seen;
                let (_, px) = seen.iter().find(|(s, _)| *s == shot.id)?;
                let look = Look {
                    lens: capture.lens(&shot.lens)?,
                    pose: Pose::default(),
                    px: DVec2::from(*px),
                };
                Some((m.at, look))
            })
            .collect();
        match place(&looks) {
            Some((pose, miss)) if miss < ASTRAY / 2.0 => {
                poses.insert(shot.id.clone(), pose);
            }
            _ => waiting.push(shot.id.clone()),
        }
    }
    if capture.shots.iter().any(|s| s.pose.is_none()) {
        known = marks(capture, &poses);
    }

    let (scale, rulers, size) = sized(capture, &known);
    let (turn, up) = level(capture, &known);
    let heading = about(DVec3::Y, capture.heading.to_radians());
    let turn = (heading * turn).normalize();
    let frame = Frame {
        scale,
        turn,
        at: capture.origin,
    };
    let mut pixels = (0.0, 0usize);
    for mark in &known {
        for (shot, px) in capture.mark(&mark.id).into_iter().flat_map(|m| &m.seen) {
            if mark.astray.contains(shot) {
                continue;
            }
            let look = poses
                .get(shot)
                .zip(capture.shot(shot))
                .and_then(|(pose, s)| {
                    Some(Look {
                        lens: capture.lens(&s.lens)?,
                        pose: *pose,
                        px: DVec2::from(*px),
                    })
                });
            if let Some(miss) = look.and_then(|l| l.miss(mark.at)) {
                pixels = (pixels.0 + miss.length_squared(), pixels.1 + 1);
            }
        }
    }
    for mark in &mut known {
        mark.at = frame.point(mark.at);
        mark.off *= scale;
    }
    Calibration {
        poses: poses
            .iter()
            .map(|(id, p)| (id.clone(), frame.pose(p)))
            .collect(),
        frame,
        waiting,
        marks: known,
        rulers,
        size,
        up,
        pixels: (pixels.0 / pixels.1.max(1) as f64).sqrt(),
    }
}

/// How far a ruler may be from what it should say, as a share of it.
const LOOSE: f64 = 0.01;

fn sized(capture: &Capture, known: &[MarkAt]) -> (f64, Vec<RulerSaid>, Claim) {
    let at = |id: &str| known.iter().find(|m| m.id == id);
    let mut said = Vec::new();
    let mut unread = Vec::new();
    for ruler in &capture.rulers {
        let ends = at(&ruler.from).zip(at(&ruler.to));
        let ends =
            ends.filter(|(a, b)| a.standing == Standing::Seen && b.standing == Standing::Seen);
        let Some((a, b)) = ends else {
            unread.push(ruler.id.clone());
            continue;
        };
        let long = a.at.distance(b.at);
        said.push((ruler, long, libm::hypot(a.off, b.off)));
    }
    // Each tells the scale with its own doubt.
    let mut sum = (0.0, 0.0);
    for (ruler, long, off) in said.iter().filter(|(r, ..)| !r.check) {
        let doubt = libm::hypot(ruler.off / ruler.metres, off / long.max(1e-9)).max(1e-5);
        let weight = 1.0 / (doubt * doubt);
        sum = (
            sum.0 + weight * ruler.metres / long.max(1e-9),
            sum.1 + weight,
        );
    }
    let measured = sum.1 > 0.0;
    let scale = if measured && capture.size_from == SizeFrom::Rulers {
        sum.0 / sum.1
    } else {
        1.0
    };
    let doubt = if measured {
        sum.1.sqrt().recip()
    } else {
        f64::INFINITY
    };
    let rulers: Vec<RulerSaid> = said
        .iter()
        .map(|(ruler, long, off)| {
            let off = libm::hypot(ruler.off, off * scale);
            let miss = (long * scale - ruler.metres).abs();
            RulerSaid {
                id: ruler.id.clone(),
                metres: ruler.metres,
                measured: long * scale,
                off,
                check: ruler.check,
                fits: miss <= (3.0 * off).max(LOOSE * ruler.metres),
            }
        })
        .collect();
    let bad = rulers.iter().find(|r| !r.fits);
    let claim = if capture.size_from == SizeFrom::Author {
        match bad {
            Some(r) => Claim::new(
                Standing::Conflicted,
                format!(
                    "You took its size as it is, but ruler \"{}\" is {:.3} m and comes out {:.3} m: use the rulers, or take that one away",
                    r.id, r.metres, r.measured
                ),
            ),
            None => Claim::new(
                Standing::Authored,
                "Its size is your word. No length here says so",
            ),
        }
    } else if let Some(r) = bad {
        Claim::new(
            Standing::Conflicted,
            format!(
                "Ruler \"{}\" is {:.3} m and comes out {:.3} m: check its marks, the lens and the other rulers",
                r.id, r.metres, r.measured
            ),
        )
    } else if !measured {
        let why = if unread.is_empty() {
            "Nothing says how big it is: measure a length between two marks"
        } else {
            "No ruler can be read: mark both its ends in two shots or more, taken from well apart"
        };
        Claim::new(Standing::Unseen, why)
    } else if doubt > 0.02 {
        Claim::new(
            Standing::Thin,
            format!(
                "Its size could be {:.0} percent off: use a longer ruler, or shots from farther apart",
                doubt * 100.0
            ),
        )
    } else if rulers.len() < 2 {
        Claim::new(
            Standing::Thin,
            "One length sets the size and nothing checks it: measure a second one, in another direction",
        )
    } else {
        Claim::new(
            Standing::Seen,
            format!(
                "{} lengths agree, to {:.1} percent",
                rulers.len(),
                doubt * 100.0
            ),
        )
    };
    (scale, rulers, claim)
}

fn level(capture: &Capture, known: &[MarkAt]) -> (DQuat, Claim) {
    let given = |up: DVec3| {
        if up.is_finite() && up.length() > 1e-6 {
            (
                arc(up, DVec3::Y),
                Claim::new(Standing::Authored, "Up is as the capture says"),
            )
        } else {
            let why = "Nothing says which way is up: mark three spots on level ground";
            (DQuat::IDENTITY, Claim::new(Standing::Unseen, why))
        }
    };
    let names = match &capture.level {
        Level::Given { up } => return given(*up),
        Level::Marks { marks } => marks,
    };
    let spots: Vec<&MarkAt> = names
        .iter()
        .filter_map(|id| {
            known
                .iter()
                .find(|m| m.id == *id && m.standing == Standing::Seen)
        })
        .collect();
    if spots.len() < 3 {
        let why = "Level ground needs three marks that two shots or more agree on";
        return (DQuat::IDENTITY, Claim::new(Standing::Unseen, why));
    }
    let middle = spots.iter().map(|m| m.at).sum::<DVec3>() / spots.len() as f64;
    // The way that sees most of the ground between them.
    let mut normal = DVec3::ZERO;
    for (n, a) in spots.iter().enumerate() {
        for b in &spots[n + 1..] {
            let c = (a.at - middle).cross(b.at - middle);
            normal += if c.dot(normal) < 0.0 { -c } else { c };
        }
    }
    let wide = spots
        .iter()
        .map(|m| m.at.distance(middle))
        .fold(0.0, f64::max);
    if normal.length() < wide * wide * 0.05 {
        let why = "The marks on level ground are nearly in one line: add one to the side";
        return (DQuat::IDENTITY, Claim::new(Standing::Thin, why));
    }
    normal = normal.normalize();
    // Cameras stand over the ground.
    let over: f64 = capture
        .shots
        .iter()
        .filter_map(|s| s.pose)
        .map(|p| (p.at - middle).dot(normal))
        .sum();
    if over < 0.0 {
        normal = -normal;
    }
    let worst = spots
        .iter()
        .map(|m| (m.at - middle).dot(normal).abs())
        .fold(0.0, f64::max);
    let off = spots.iter().map(|m| m.off).fold(0.0, f64::max);
    let turn = arc(normal, DVec3::Y);
    if worst > (3.0 * off).max(wide * 0.02) {
        let why = "The marks on level ground aren't level with each other: check them";
        return (turn, Claim::new(Standing::Conflicted, why));
    }
    let tilt = libm::atan2(off, wide).to_degrees();
    let why = format!("{} marks lie level, to {tilt:.1} degrees", spots.len());
    (turn, Claim::new(Standing::Seen, why))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{Mark, Ruler, Shot, Source};

    /// A few spots of a room, and photos of them from all round.
    fn room(bias: f64, big: f64) -> (Capture, Vec<DVec3>) {
        let spots: Vec<DVec3> = [
            [0.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [0.0, 0.0, 1.5],
            [2.0, 0.0, 1.5],
            [0.2, 1.2, 0.1],
            [1.8, 0.8, 1.2],
            [1.0, 1.6, 0.7],
            [0.4, 0.5, 1.4],
        ]
        .map(DVec3::from)
        .to_vec();
        let truth = Lens::flat("l", [640, 480], 500.0);
        let told = Lens::flat("l", [640, 480], 500.0 * bias);
        let mut capture = Capture {
            lenses: vec![told],
            ..Capture::default()
        };
        let mut seen = vec![vec![]; spots.len()];
        for n in 0..7 {
            let a = n as f64 * 0.8;
            let at = DVec3::new(
                1.0 + 3.4 * a.cos(),
                1.0 + 0.25 * n as f64,
                0.7 + 3.4 * a.sin(),
            );
            let pose = Pose::looking(at, DVec3::new(1.0, 0.7, 0.7));
            let id = format!("s{n}");
            for (k, p) in spots.iter().enumerate() {
                let px = truth.see(pose.within(*p)).unwrap();
                // Nobody clicks on the very spot.
                let slip = DVec2::new(
                    ((n * 7 + k * 3) % 5) as f64 - 2.0,
                    ((n + k * 5) % 5) as f64 - 2.0,
                );
                let px = px + slip * 0.2;
                if truth.holds(px) {
                    seen[k].push((id.clone(), [px.x, px.y]));
                }
            }
            capture.shots.push(Shot {
                id,
                lens: "l".into(),
                photo: Some(Source::default()),
                pose: Some(Pose {
                    at: pose.at * big,
                    ..pose
                }),
                ..Shot::default()
            });
        }
        for (k, seen) in seen.into_iter().enumerate() {
            capture.marks.push(Mark {
                id: format!("m{k}"),
                seen,
                ..Mark::default()
            });
        }
        (capture, spots)
    }

    fn ruler(spots: &[DVec3], a: usize, b: usize, check: bool) -> Ruler {
        Ruler {
            id: format!("r{a}{b}"),
            from: format!("m{a}"),
            to: format!("m{b}"),
            metres: spots[a].distance(spots[b]),
            off: 0.002,
            check,
        }
    }

    #[test]
    fn photos_alone_never_say_how_big_it_is() {
        // A room and a hundredth of it look the same, and both fit.
        for big in [1.0, 0.01, 40.0] {
            let (mut capture, spots) = room(1.0, big);
            let blind = calibrate(&capture);
            assert!(blind.pixels < 1.0, "{}", blind.pixels);
            assert_eq!(blind.size.standing, Standing::Unseen);
            capture.rulers.push(ruler(&spots, 0, 1, false));
            assert_eq!(
                calibrate(&capture).size.standing,
                Standing::Thin,
                "one only"
            );
            capture.rulers.push(ruler(&spots, 0, 2, true));
            let sure = calibrate(&capture);
            assert!(sure.size.holds(), "{:?}", sure.size);
            assert!((sure.frame.scale * big - 1.0).abs() < 0.005);
            for (mark, spot) in sure.marks.iter().zip(&spots) {
                assert!(mark.at.distance(*spot) < 0.01, "{mark:?} {spot}");
                assert!(mark.off < 0.01);
            }
        }
    }

    /// Seen from one side, a lens told wrong still fits its photos within a
    /// click or so. Lengths in two directions tell. Seen from all round its
    /// error cancels out, and the lengths are right again.
    #[test]
    fn a_lens_told_wrong_is_caught_by_rulers_where_it_matters() {
        let said = |bias: f64, side: bool| {
            let (mut capture, spots) = room(bias, 1.0);
            if side {
                for shot in &mut capture.shots[3..] {
                    shot.off = true;
                }
            }
            for (a, b, check) in [(0, 1, false), (0, 2, false), (4, 5, true), (0, 6, true)] {
                capture.rulers.push(ruler(&spots, a, b, check));
            }
            let said = calibrate(&capture);
            let miss = |r: &RulerSaid| (r.measured / r.metres - 1.0).abs();
            let worst = said.rulers.iter().map(miss).fold(0.0, f64::max);
            println!(
                "{bias} {side}: {:.2} px, {worst:.4}, {:?}",
                said.pixels, said.size
            );
            (said, worst)
        };
        assert!(said(1.0, true).0.size.holds());
        let mut caught = 0;
        for (bias, side) in [1.03, 1.06, 1.1, 1.15, 1.2, 0.9, 0.85]
            .iter()
            .flat_map(|b| [(*b, true), (*b, false)])
        {
            // Either it is caught, or every length is right all the same.
            let (wrong, worst) = said(bias, side);
            let holds = wrong.size.holds();
            assert!(!holds || worst < 0.025, "{bias} {side} {worst}");
            caught += usize::from(!holds);
        }
        assert!(caught >= 3, "{caught}");
    }

    #[test]
    fn a_wrong_click_is_left_out_and_named() {
        let (mut capture, spots) = room(1.0, 1.0);
        capture.marks[3].seen[2].1 = [20.0, 20.0];
        let shot = capture.marks[3].seen[2].0.clone();
        let mark = &calibrate(&capture).marks[3];
        assert_eq!(mark.astray, vec![shot]);
        assert!(mark.at.distance(spots[3]) < 0.01);
    }

    #[test]
    fn shots_side_by_side_are_no_measure() {
        let (mut capture, spots) = room(1.0, 1.0);
        capture.shots.truncate(2);
        let near = capture.shots[0].pose.unwrap();
        let lens = capture.lenses[0].clone();
        let next = Pose {
            at: near.at + near.turn * DVec3::X * 0.02,
            ..near
        };
        capture.shots[1].pose = Some(next);
        for (k, mark) in capture.marks.iter_mut().enumerate() {
            mark.seen.clear();
            for (id, pose) in [("s0", near), ("s1", next)] {
                let px = lens.see(pose.within(spots[k])).unwrap();
                mark.seen.push((id.into(), [px.x, px.y]));
            }
        }
        capture.rulers.push(ruler(&spots, 0, 1, false));
        capture.rulers.push(ruler(&spots, 0, 2, true));
        let said = calibrate(&capture);
        assert!(said.marks.iter().all(|m| m.standing == Standing::Thin));
        assert!(!said.size.holds(), "{:?}", said.size);
    }

    #[test]
    fn a_photo_nobody_placed_finds_its_place_by_marks() {
        let (mut capture, _) = room(1.0, 1.0);
        let truth = capture.shots[4].pose.take().unwrap();
        let said = calibrate(&capture);
        assert!(said.waiting.is_empty());
        let found = said.poses["s4"];
        assert!(found.at.distance(truth.at) < 0.03, "{found:?} {truth:?}");
        assert!(found.turn.dot(truth.turn).abs() > 0.99999);
        // With only a few marks it waits.
        for mark in capture.marks.iter_mut().skip(4) {
            mark.seen.retain(|(s, _)| s != "s4");
        }
        assert_eq!(calibrate(&capture).waiting, vec!["s4".to_string()]);
    }

    #[test]
    fn level_ground_says_which_way_is_up() {
        let (mut capture, _) = room(1.0, 1.0);
        let lean = about(DVec3::new(0.6, 0.0, 0.8), 0.7);
        for shot in &mut capture.shots {
            let pose = shot.pose.as_mut().unwrap();
            *pose = Pose {
                at: lean * pose.at,
                turn: (lean * pose.turn).normalize(),
            };
        }
        capture.level = Level::Marks {
            marks: ["m0", "m1", "m2", "m3"].map(String::from).to_vec(),
        };
        let said = calibrate(&capture);
        assert_eq!(said.up.standing, Standing::Seen, "{:?}", said.up);
        let heights: Vec<f64> = said.marks.iter().map(|m| m.at.y).collect();
        assert!((heights[4] - heights[0] - 1.2).abs() < 0.01, "{heights:?}");
        assert!((heights[3] - heights[0]).abs() < 0.01);
        // One that is up on a bench isn't level ground.
        capture.level = Level::Marks {
            marks: ["m0", "m1", "m2", "m6"].map(String::from).to_vec(),
        };
        let said = calibrate(&capture);
        assert!(said.up.standing == Standing::Seen || said.up.standing == Standing::Conflicted);
        capture.level = Level::Marks {
            marks: ["m0", "m1", "m2", "m3", "m6"].map(String::from).to_vec(),
        };
        assert_eq!(calibrate(&capture).up.standing, Standing::Conflicted);
    }
}
