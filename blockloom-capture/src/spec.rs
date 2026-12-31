//! The `.blockcapture` document: what was captured, by whose leave, how it was
//! measured, and what its author decided about it. It is kept beside the raw
//! files, where no build looks.

use crate::camera::{Frame, Lens, Orient, Pose};
use glam::DVec3;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const FORMAT: u32 = 1;
pub const EXTENSION: &str = "blockcapture";

/// The most of each thing a capture holds.
pub const MAX_SHOTS: usize = 600;
pub const MAX_MARKS: usize = 400;

/// By what right a capture is used at all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Basis {
    /// Nobody said yet, so nothing is made from it.
    #[default]
    Unsaid,
    /// Its author made it of a place or thing they may use.
    Own,
    /// Somebody else allowed it. The note says who and for what.
    Allowed,
    /// Drawn by a program. No real place is in it.
    Synthetic,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Leave {
    pub basis: Basis,
    pub note: String,
    /// Whether what is made from it may be in a game that others get.
    pub share: bool,
}

/// One raw file, as it was brought in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    /// Beside the document.
    pub file: String,
    pub sha256: String,
}

/// What the numbers of a depth map mean.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DepthKind {
    /// Along the way the camera looks.
    #[default]
    Ahead,
    /// Straight from the camera to the spot.
    Range,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DepthSource {
    #[serde(flatten)]
    pub source: Source,
    /// How long one step of the file is, in the lengths the poses are in:
    /// metres, unless rulers say otherwise.
    pub step: f64,
    #[serde(default)]
    pub kind: DepthKind,
    /// How far off it usually is one metre away. It grows with the square.
    #[serde(default = "usual_off")]
    pub off: f64,
    /// Farther than this it isn't trusted. 0 trusts all of it.
    #[serde(default)]
    pub far: f64,
    /// Its own lens, when it isn't the photo's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lens: Option<String>,
}

fn usual_off() -> f64 {
    0.004
}

/// One time the shutter went: a photo, a depth map or both from one spot.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shot {
    pub id: String,
    pub lens: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub photo: Option<Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub depth: Option<DepthSource>,
    /// Which way up the photo's pixels are stored. The lens is the upright
    /// picture's.
    pub orient: Orient,
    /// Where it was taken from, as the capture was measured. Without one it
    /// waits until it can be placed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Pose>,
    /// Shots taken in one go, that would all be wrong together.
    pub pass: String,
    /// Kept out of everything that is made, to check it with.
    pub held: bool,
    pub off: bool,
}

/// A cloud of points or a mesh from a scanner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scan {
    pub id: String,
    #[serde(flatten)]
    pub source: Source,
    /// How long one step of the file is, in the lengths the poses are in.
    pub step: f64,
    #[serde(default)]
    pub pose: Pose,
    /// Where the scanner stood, in the file's own space. Only then does it
    /// say what was empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stood: Option<DVec3>,
    /// How far off a point usually is, in metres.
    #[serde(default = "usual_off")]
    pub off: f64,
    #[serde(default)]
    pub pass: String,
    #[serde(default)]
    pub held: bool,
}

/// A spot that can be told in more than one picture.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub id: String,
    pub name: String,
    /// The shot, and the pixel in its upright photo.
    pub seen: Vec<(String, [f64; 2])>,
}

/// A length somebody measured between two marks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ruler {
    pub id: String,
    pub from: String,
    pub to: String,
    pub metres: f64,
    /// How far off the tape may be.
    #[serde(default = "usual_tape")]
    pub off: f64,
    /// Not used to find the size, only to see whether it came out right.
    #[serde(default)]
    pub check: bool,
}

fn usual_tape() -> f64 {
    0.003
}

/// Which way is up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "from")]
pub enum Level {
    /// Known by the device, as a way in the capture's own space.
    Given { up: DVec3 },
    /// Three marks or more on level ground.
    Marks { marks: Vec<String> },
}

impl Default for Level {
    fn default() -> Self {
        Self::Given { up: DVec3::Y }
    }
}

/// Who says how big it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SizeFrom {
    /// The rulers, which have to agree.
    #[default]
    Rulers,
    /// Its author, who takes it as it is. It is their word and no measure.
    Author,
}

/// What a piece is for. A guess from its shape is only ever offered.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum Role {
    /// Nobody said yet.
    #[default]
    Unsaid,
    /// Floors, walls and ceilings: stands where it is.
    Building,
    /// Something in the place that stays put.
    Fixture,
    /// Something to pick up or push about.
    Loose,
    /// Open land, as a Terrain.
    Land,
}

/// What a piece's shape is taken to be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Form {
    /// What was seen, and nothing else.
    #[default]
    AsSeen,
    /// Flat, with straight edges and openings.
    Slab,
    Box,
    Post,
    /// A height for every spot.
    Land,
}

/// What stops a body at a piece.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Solid {
    /// What suits its shape.
    #[default]
    Shape,
    /// Its own surface, triangle by triangle. Only for what stays put.
    Surface,
    Hull,
    None,
}

/// What an author decided about one piece. It outlives working the capture
/// out again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decision {
    pub name: String,
    pub role: Role,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<Form>,
    pub solid: Solid,
    /// Left out of the scene.
    pub skip: bool,
    /// Close what wasn't seen, by the author's own word.
    pub fill: bool,
    /// Moved and stretched from what was worked out, in metres.
    pub shift: [f64; 3],
    pub grow: [f64; 3],
    /// Joined into another piece.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
    /// How rough and how metal its surface is. No photo says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rough: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metal: Option<f64>,
    /// How heavy a loose one is, in kilograms. Left out, its size says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mass: Option<f64>,
    /// A hand in VR can pick it up.
    pub grab: bool,
    /// A plain color in place of what the photos say.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub paint: String,
}

/// Splats trained on the same photos, to look at in the editor and no more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Splats {
    #[serde(flatten)]
    pub source: Source,
    /// Of the capture's own lengths, how long one of the file's is.
    pub step: f64,
}

/// Something its author added because nobody saw it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Added {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(flatten)]
    pub shape: AddedShape,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub role: Role,
    #[serde(default)]
    pub solid: Solid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape")]
pub enum AddedShape {
    Box {
        at: [f64; 3],
        size: [f64; 3],
        /// Degrees about up.
        #[serde(default)]
        turn: f64,
    },
    /// A wall, floor or ceiling cut through a piece: where it is open.
    Opening {
        piece: String,
        /// The lowest corner and the size, along the slab.
        at: [f64; 2],
        size: [f64; 2],
    },
}

/// How a piece was known the last time, so the same thing keeps its name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub way: [f64; 3],
    pub area: f64,
}

/// A box to work inside.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub lo: [f64; 3],
    pub hi: [f64; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    pub version: u32,
    pub id: String,
    pub name: String,
    /// Moves on with every change of this document.
    pub revision: u64,
    pub leave: Leave,
    pub lenses: Vec<Lens>,
    pub shots: Vec<Shot>,
    pub scans: Vec<Scan>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub splats: Option<Splats>,
    pub marks: Vec<Mark>,
    pub rulers: Vec<Ruler>,
    pub level: Level,
    pub size_from: SizeFrom,
    /// Which way is ahead in the world, in degrees, and where the middle is.
    pub heading: f64,
    pub origin: DVec3,
    pub region: Option<Region>,
    /// Metres along a cell of what is worked out.
    pub cell: f64,
    /// Work depth out from photos that came without.
    pub stereo: bool,
    /// Open land rather than rooms and things.
    pub land: bool,
    pub decisions: BTreeMap<String, Decision>,
    pub added: Vec<Added>,
    pub known: BTreeMap<String, Known>,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            version: FORMAT,
            id: String::new(),
            name: "Capture".into(),
            revision: 0,
            leave: Leave::default(),
            lenses: vec![],
            shots: vec![],
            scans: vec![],
            splats: None,
            marks: vec![],
            rulers: vec![],
            level: Level::default(),
            size_from: SizeFrom::default(),
            heading: 0.0,
            origin: DVec3::ZERO,
            region: None,
            cell: 0.03,
            stereo: false,
            land: false,
            decisions: BTreeMap::new(),
            added: vec![],
            known: BTreeMap::new(),
        }
    }
}

impl Capture {
    pub fn parse(text: &str) -> Result<Self, String> {
        let head: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("That capture can't be read: {e}"))?;
        let version = head["version"].as_u64().unwrap_or(0);
        if version > u64::from(FORMAT) {
            return Err("That capture was made by a newer Blockloom: update to open it".into());
        }
        let capture: Self =
            serde_json::from_value(head).map_err(|e| format!("That capture can't be read: {e}"))?;
        capture.check()?;
        Ok(capture)
    }

    pub fn write(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }

    pub fn lens(&self, id: &str) -> Option<&Lens> {
        self.lenses.iter().find(|l| l.id == id)
    }

    pub fn shot(&self, id: &str) -> Option<&Shot> {
        self.shots.iter().find(|s| s.id == id)
    }

    pub fn mark(&self, id: &str) -> Option<&Mark> {
        self.marks.iter().find(|m| m.id == id)
    }

    /// Every raw file it names.
    pub fn sources(&self) -> impl Iterator<Item = &Source> {
        let shots = self.shots.iter().flat_map(|s| {
            let depth = s.depth.as_ref().map(|d| &d.source);
            s.photo.iter().chain(depth)
        });
        let splats = self.splats.iter().map(|s| &s.source);
        shots
            .chain(self.scans.iter().map(|s| &s.source))
            .chain(splats)
    }

    /// Whether the document holds together. What it can't settle by itself,
    /// such as how big things are, is for `calibrate` to say.
    pub fn check(&self) -> Result<(), String> {
        if self.shots.len() > MAX_SHOTS {
            return Err(format!(
                "A capture takes up to {MAX_SHOTS} shots and this has {}: leave some out",
                self.shots.len()
            ));
        }
        if self.marks.len() > MAX_MARKS {
            return Err(format!(
                "A capture takes up to {MAX_MARKS} marks: take some away"
            ));
        }
        if !(0.004..=2.0).contains(&self.cell) {
            return Err("The detail has to be between 4 mm and 2 m: change it".into());
        }
        unique("lens", self.lenses.iter().map(|l| &l.id))?;
        unique("shot", self.shots.iter().map(|s| &s.id))?;
        unique("scan", self.scans.iter().map(|s| &s.id))?;
        unique("mark", self.marks.iter().map(|m| &m.id))?;
        unique("ruler", self.rulers.iter().map(|r| &r.id))?;
        unique("added thing", self.added.iter().map(|a| &a.id))?;
        for lens in &self.lenses {
            lens.check()?;
        }
        for source in self.sources() {
            plain(&source.file)?;
        }
        for shot in &self.shots {
            let named = |why: String| format!("Shot \"{}\": {why}", shot.id);
            let lens = self
                .lens(&shot.lens)
                .ok_or_else(|| named(format!("there is no lens \"{}\"", shot.lens)))?;
            if shot.photo.is_none() && shot.depth.is_none() {
                return Err(named("it has neither a photo nor a depth map".into()));
            }
            if let Some(pose) = &shot.pose {
                pose.check().map_err(named)?;
            }
            if let Some(depth) = &shot.depth {
                step(depth.step).map_err(named)?;
                let own = depth.lens.as_deref();
                let own = own.map(|id| self.lens(id).ok_or(id)).transpose();
                own.map_err(|id| named(format!("there is no lens \"{id}\"")))?;
                if !(depth.off.is_finite() && depth.off > 0.0 && depth.far >= 0.0) {
                    return Err(named("say how far off its depth usually is".into()));
                }
            }
            if lens.kind == crate::camera::LensKind::Round && shot.photo.is_some() {
                return Err(named(
                    "a photo that goes all the way round isn't read yet: cut it into flat ones"
                        .into(),
                ));
            }
        }
        if let Some(splats) = &self.splats {
            step(splats.step).map_err(|why| format!("The splats: {why}"))?;
        }
        for scan in &self.scans {
            let named = |why: String| format!("Scan \"{}\": {why}", scan.id);
            step(scan.step).map_err(named)?;
            scan.pose.check().map_err(named)?;
            if scan.stood.is_some_and(|p| !p.is_finite()) || scan.off.is_nan() || scan.off <= 0.0 {
                return Err(named("say where the scanner stood in metres".into()));
            }
        }
        for mark in &self.marks {
            let mut shots = BTreeSet::new();
            for (shot, px) in &mark.seen {
                let title = if mark.name.is_empty() {
                    &mark.id
                } else {
                    &mark.name
                };
                if self.shot(shot).is_none() {
                    return Err(format!("Mark \"{title}\" is in a shot that isn't here"));
                }
                if !shots.insert(shot) {
                    return Err(format!("Mark \"{title}\" is twice in one shot"));
                }
                if !px.iter().all(|v| v.is_finite()) {
                    return Err(format!("Mark \"{title}\" is nowhere in a shot"));
                }
            }
        }
        for ruler in &self.rulers {
            for end in [&ruler.from, &ruler.to] {
                if self.mark(end).is_none() {
                    return Err(format!(
                        "Ruler \"{}\" ends at a mark that isn't here",
                        ruler.id
                    ));
                }
            }
            if ruler.from == ruler.to || !(ruler.metres > 0.0 && ruler.metres < 1e5) {
                return Err(format!(
                    "Ruler \"{}\" needs two marks and a length in metres",
                    ruler.id
                ));
            }
        }
        if let Some(Region { lo, hi }) = self.region
            && !(0..3).all(|a| lo[a].is_finite() && hi[a].is_finite() && hi[a] > lo[a])
        {
            return Err(
                "The part to work on is empty: give it a lowest and a highest corner".into(),
            );
        }
        Ok(())
    }

    /// Whether anything may be made from it at all.
    pub fn allowed(&self) -> Result<(), String> {
        match self.leave.basis {
            Basis::Unsaid => Err(
                "Say first whose capture this is: your own, one you were allowed to use, or a made-up one"
                    .into(),
            ),
            Basis::Allowed if self.leave.note.trim().is_empty() => {
                Err("Write down who allowed this capture, and for what".into())
            }
            _ => Ok(()),
        }
    }

    /// An id nobody here has, from what somebody called it.
    pub fn fresh(&self, wish: &str) -> String {
        let taken = |id: &str| {
            self.shot(id).is_some()
                || self.mark(id).is_some()
                || self.lens(id).is_some()
                || self.scans.iter().any(|s| s.id == id)
                || self.rulers.iter().any(|r| r.id == id)
                || self.added.iter().any(|a| a.id == id)
        };
        let word: String = wish
            .trim()
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let word = word.trim_matches('-');
        let word = if word.is_empty() { "thing" } else { word };
        if !taken(word) {
            return word.into();
        }
        (2..)
            .map(|n| format!("{word}-{n}"))
            .find(|id| !taken(id))
            .unwrap_or_default()
    }
}

fn step(step: f64) -> Result<(), String> {
    if step.is_finite() && step > 0.0 && step < 1e4 {
        return Ok(());
    }
    Err("say how many metres one step of the file is".into())
}

/// A file right beside the document or in a folder under it.
fn plain(path: &str) -> Result<(), String> {
    let bad = path.is_empty()
        || path.contains(['\\', ':', '\0'])
        || path
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..");
    if bad {
        return Err(format!(
            "\"{path}\" isn't a file of this capture: bring it in again"
        ));
    }
    Ok(())
}

fn unique<'a>(what: &str, ids: impl Iterator<Item = &'a String>) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for id in ids {
        if id.is_empty() {
            return Err(format!("A {what} has no id"));
        }
        if !seen.insert(id) {
            return Err(format!(
                "Two of a kind have the id \"{id}\": rename one {what}"
            ));
        }
    }
    Ok(())
}

/// How a capture lies in the world, once that is known.
pub type Placed = Frame;

#[cfg(test)]
mod tests {
    use super::*;

    fn one() -> Capture {
        Capture {
            id: "a".into(),
            lenses: vec![Lens::flat("l", [640, 480], 500.0)],
            shots: vec![Shot {
                id: "s".into(),
                lens: "l".into(),
                photo: Some(Source {
                    file: "photos/s.jpg".into(),
                    sha256: String::new(),
                }),
                pose: Some(Pose::default()),
                ..Shot::default()
            }],
            ..Capture::default()
        }
    }

    #[test]
    fn it_reads_what_it_wrote() {
        let capture = one();
        assert_eq!(Capture::parse(&capture.write()).unwrap(), capture);
        let newer = capture
            .write()
            .replacen("\"version\": 1", "\"version\": 9", 1);
        assert!(Capture::parse(&newer).unwrap_err().contains("newer"));
    }

    #[test]
    fn a_broken_one_is_refused_with_what_to_do() {
        type Break = fn(&mut Capture);
        let cases: [(Break, &str); 11] = [
            (|c| c.shots[0].lens = "x".into(), "no lens"),
            (|c| c.shots.push(c.shots[0].clone()), "Two of a kind"),
            (|c| c.shots[0].photo = None, "neither"),
            (
                |c| c.shots[0].pose.as_mut().unwrap().turn.w = 3.0,
                "no rotation",
            ),
            (
                |c| c.shots[0].pose.as_mut().unwrap().at.x = f64::NAN,
                "nowhere",
            ),
            (
                |c| c.shots[0].photo.as_mut().unwrap().file = "../secret.jpg".into(),
                "isn't a file",
            ),
            (
                |c| c.shots[0].photo.as_mut().unwrap().file = "/etc/passwd".into(),
                "isn't a file",
            ),
            (|c| c.cell = 0.0, "detail"),
            (
                |c| {
                    c.region = Some(Region {
                        lo: [0.0; 3],
                        hi: [0.0; 3],
                    })
                },
                "empty",
            ),
            (
                |c| {
                    c.marks.push(Mark {
                        id: "m".into(),
                        seen: vec![("gone".into(), [1.0, 1.0])],
                        ..Mark::default()
                    })
                },
                "isn't here",
            ),
            (
                |c| {
                    c.rulers.push(Ruler {
                        id: "r".into(),
                        from: "a".into(),
                        to: "b".into(),
                        metres: 1.0,
                        off: 0.0,
                        check: false,
                    })
                },
                "ends at a mark",
            ),
        ];
        for (n, (breaks, says)) in cases.into_iter().enumerate() {
            let mut capture = one();
            breaks(&mut capture);
            let why = capture.check().unwrap_err();
            assert!(why.contains(says), "{n}: {why}");
        }
    }

    #[test]
    fn nothing_is_made_until_somebody_says_whose_it_is() {
        let mut capture = one();
        assert!(capture.allowed().is_err());
        capture.leave.basis = Basis::Allowed;
        assert!(capture.allowed().is_err(), "by whom?");
        capture.leave.note = "The museum, for this game".into();
        assert!(capture.allowed().is_ok());
    }
}
