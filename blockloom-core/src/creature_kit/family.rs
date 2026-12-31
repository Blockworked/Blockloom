//! A planar part graph. A stable number names an attachment even after a rename.
mod game;
mod geometry;
#[cfg(test)]
mod tests;
use super::draw;
pub use game::{build, review_project};
pub use geometry::{FLOOR, HOLD, Layout, Motion, Piece, RADIUS, STROKE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Anchor,
    Plate,
    Eye,
    Grip,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Socket {
    Top,
    Left,
    Right,
    Bottom,
    Front,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Joint {
    Fixed,
    Pulse,
    Reach,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Pattern {
    Plain,
    Band,
    Twin,
    Chevron,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Display,
    Lift,
    Store,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Hold,
    Tap,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ink {
    Lagoon,
    Rose,
    Violet,
    Jade,
    Amber,
    Navy,
}
impl Ink {
    pub fn color(self) -> &'static str {
        match self {
            Self::Lagoon => "#168894",
            Self::Rose => "#d64467",
            Self::Violet => "#7a58b5",
            Self::Jade => "#207d68",
            Self::Amber => "#c85b33",
            Self::Navy => "#294767",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: u32,
    pub name: String,
    pub parent: Option<u32>,
    pub role: Role,
    pub socket: Socket,
    /// Sideways distance along the chosen face, in pixels.
    pub offset: i32,
    pub joint: Joint,
    #[serde(default = "default_pulse")]
    pub pulse: u8,
    pub width: u16,
    pub height: u16,
    pub ink: Ink,
    pub pattern: Pattern,
    pub lock_mark: bool,
    pub lock_size: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Family {
    pub version: u16,
    pub key: String,
    pub name: String,
    pub next: u32,
    pub parts: Vec<Part>,
    pub action: Action,
    pub call: Call,
    pub range: u16,
    pub seed: u32,
    pub habitat: Habitat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Habitat {
    /// Half width and offset of the opening in the two shelter walls.
    pub gap: i32,
    pub shift: i32,
    pub target: i32,
}

fn default_pulse() -> u8 {
    10
}

impl Default for Habitat {
    fn default() -> Self {
        Self {
            gap: 36,
            shift: 0,
            target: 20,
        }
    }
}

impl Family {
    pub fn blank() -> Self {
        Self {
            version: 1,
            key: uuid::Uuid::new_v4().simple().to_string(),
            name: "New family".into(),
            next: 1,
            parts: vec![],
            action: Action::Display,
            call: Call::Hold,
            range: 180,
            seed: 1,
            habitat: Habitat::default(),
        }
    }

    pub fn part(&self, id: u32) -> Option<&Part> {
        self.parts.iter().find(|p| p.id == id)
    }

    pub fn add(&mut self, parent: Option<u32>, role: Role, socket: Socket) -> Result<u32, String> {
        if self.parts.len() >= 24 || self.next == u32::MAX {
            return Err("Part limit reached: use at most 24 parts".into());
        }
        if role == Role::Anchor {
            if parent.is_some() || !self.parts.is_empty() {
                return Err("Already anchored: add a plate or socket to the existing base".into());
            }
        } else if parent.and_then(|id| self.part(id)).is_none() {
            return Err("No socket: select a parent part first".into());
        }
        let (width, height, joint, ink, pattern) = match role {
            Role::Anchor => (112, 44, Joint::Fixed, Ink::Navy, Pattern::Band),
            Role::Eye => (26, 26, Joint::Fixed, Ink::Navy, Pattern::Plain),
            Role::Grip => (32, 108, Joint::Reach, Ink::Amber, Pattern::Plain),
            Role::Plate if matches!(socket, Socket::Left | Socket::Right) => {
                (88, 44, Joint::Pulse, Ink::Rose, Pattern::Chevron)
            }
            Role::Plate
                if parent
                    .and_then(|id| self.part(id))
                    .is_some_and(|p| matches!(p.socket, Socket::Left | Socket::Right)) =>
            {
                (40, 68, Joint::Fixed, Ink::Violet, Pattern::Twin)
            }
            Role::Plate => (72, 112, Joint::Fixed, Ink::Lagoon, Pattern::Plain),
        };
        let id = self.next;
        self.next += 1;
        self.parts.push(Part {
            id,
            name: format!("{role:?} {id}"),
            parent,
            role,
            socket,
            offset: 0,
            joint,
            pulse: default_pulse(),
            width,
            height,
            ink,
            pattern,
            lock_size: false,
            lock_mark: false,
        });
        Ok(id)
    }

    pub fn mirror(&mut self, id: u32) -> Result<u32, String> {
        let mut p = self
            .part(id)
            .ok_or("Missing part: select a side part")?
            .clone();
        p.socket = match p.socket {
            Socket::Left => Socket::Right,
            Socket::Right => Socket::Left,
            _ => return Err("No lateral socket: select a left or right part".into()),
        };
        let copy = self.add(p.parent, p.role, p.socket)?;
        p.id = copy;
        p.name = format!("{:?} {copy}", p.role);
        *self.parts.last_mut().unwrap() = p;
        Ok(copy)
    }

    pub fn remove(&mut self, id: u32) -> Result<(), String> {
        if let Some(child) = self.parts.iter().find(|p| p.parent == Some(id)) {
            return Err(format!(
                "{} depends on this part: move or remove it first",
                child.name
            ));
        }
        self.parts.retain(|p| p.id != id);
        Ok(())
    }

    /// Unselected parts, behavior, topology and protected traits remain authored.
    pub fn propose(&self, seed: u32, selection: &BTreeSet<u32>) -> Result<Self, String> {
        self.validate_structure()?;
        if selection.is_empty() || selection.iter().any(|&id| self.part(id).is_none()) {
            return Err("Selection changed: choose at least one existing part".into());
        }
        let mut next = self.clone();
        next.seed = seed;
        for p in &mut next.parts {
            if !selection.contains(&p.id) {
                continue;
            }
            let n = |key: &str| draw(seed.into(), &self.key, &format!("{}/{key}", p.id));
            if !p.lock_size {
                let vary = |v: u16, key: &str| {
                    (i32::from(v) + (n(key) % 7) as i32 * 4 - 12).clamp(20, 160) as u16
                };
                if p.joint == Joint::Pulse {
                    p.pulse = 4 + 2 * (n("pulse") % 5) as u8;
                }
                p.width = vary(p.width, "width");
                p.height = if p.role == Role::Eye {
                    p.width
                } else {
                    vary(p.height, "height")
                };
            }
            if !p.lock_mark && !matches!(p.role, Role::Eye | Role::Grip) {
                p.pattern = [
                    Pattern::Twin,
                    Pattern::Chevron,
                    Pattern::Band,
                    Pattern::Plain,
                ][(n("mark") % 4) as usize];
                p.ink = [
                    Ink::Lagoon,
                    Ink::Rose,
                    Ink::Violet,
                    Ink::Jade,
                    Ink::Amber,
                    Ink::Navy,
                ][(n("ink") % 6) as usize];
            }
        }
        Ok(next)
    }

    pub fn changes(&self, other: &Self) -> Vec<String> {
        let mut lines = vec![];
        for p in &other.parts {
            if let Some(old) = self.part(p.id) {
                if (p.width, p.height) != (old.width, old.height) {
                    lines.push(format!(
                        "{}   {} x {} to {} x {}",
                        p.name, old.width, old.height, p.width, p.height
                    ));
                }
                if old.pulse != p.pulse {
                    lines.push(format!(
                        "{}   pulse {} to {} px",
                        p.name, old.pulse, p.pulse
                    ));
                }
                if (p.pattern, p.ink) != (old.pattern, old.ink) {
                    lines.push(format!(
                        "{}   {:?} {:?} to {:?} {:?}",
                        p.name, old.ink, old.pattern, p.ink, p.pattern
                    ));
                }
                if (p.socket, p.offset, p.joint, p.parent)
                    != (old.socket, old.offset, old.joint, old.parent)
                {
                    lines.push(format!(
                        "{}   {:?} joint on {:?}",
                        p.name, p.joint, p.socket
                    ));
                }
            } else {
                lines.push(format!("Add {}", p.name))
            }
        }
        for p in &self.parts {
            if other.part(p.id).is_none() {
                lines.push(format!("Remove {}", p.name))
            }
        }
        if (self.action, self.call, self.range) != (other.action, other.call, other.range) {
            lines.push(format!(
                "{:?} via {:?} at {} px",
                other.action, other.call, other.range
            ))
        }
        lines
    }

    pub fn validate_structure(&self) -> Result<(), String> {
        if self.version != 1 || uuid::Uuid::parse_str(&self.key).is_err() {
            return Err(
                "Unknown family revision: open the saved game or load a version 1 family".into(),
            );
        }
        if !valid_name(&self.name) || self.name.contains(['/', '\\']) {
            return Err(
                "Invalid family name: use 1 to 40 printable characters without slashes".into(),
            );
        }
        if self.parts.is_empty() || self.parts.len() > 24 {
            return Err(
                "Empty or oversized family: start with one anchor and use up to 24 parts".into(),
            );
        }
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        for p in &self.parts {
            let problem = |s: &str| format!("{} (part {}) {s}", p.name, p.id);
            if !valid_name(&p.name)
                || !names.insert(p.name.to_lowercase())
                || p.id == 0
                || p.id >= self.next
                || !ids.insert(p.id)
            {
                return Err(problem(
                    "has a missing or duplicate identity: give each part a distinct name and ID",
                ));
            }
            if !(20..=160).contains(&p.width)
                || !(20..=160).contains(&p.height)
                || p.offset.unsigned_abs() > 120
            {
                return Err(problem(
                    "is out of bounds: use 20 to 160 px and an offset within 120 px",
                ));
            }
            if !(4..=12).contains(&p.pulse) {
                return Err(problem("has excessive travel: use a 4 to 12 px pulse"));
            }
            if p.role == Role::Anchor {
                if p.parent.is_some() || p.joint != Joint::Fixed || p.offset != 0 {
                    return Err(problem(
                        "has a floating anchor: use a fixed root without offset",
                    ));
                }
            } else if p.parent.and_then(|id| self.part(id)).is_none() {
                return Err(problem("has no socket: reconnect it to a parent"));
            }
            let mut at = Some(p);
            let mut seen = BTreeSet::new();
            while let Some(part) = at {
                if !seen.insert(part.id) {
                    return Err(problem(
                        "has a socket cycle: attach to an ancestor outside this branch",
                    ));
                }
                at = part.parent.and_then(|id| self.part(id));
            }
            if (p.role == Role::Grip) != (p.joint == Joint::Reach)
                || (p.role == Role::Grip && p.socket != Socket::Top)
            {
                return Err(problem(
                    "has an invalid reach joint: only a grip on a top socket can extend",
                ));
            }
            if p.role == Role::Eye
                && (p.socket != Socket::Front || p.width != p.height || p.joint != Joint::Fixed)
            {
                return Err(problem(
                    "needs a square face plate: attach a fixed eye on the front",
                ));
            }
            if (p.role == Role::Eye || p.role == Role::Grip) && p.pattern != Pattern::Plain {
                return Err(problem(
                    "has a reserved surface: keep the contact and eye clear",
                ));
            }
            if p.role != Role::Eye && p.socket == Socket::Front && p.role != Role::Anchor {
                return Err(problem(
                    "has a reserved front mount: choose a side for this part",
                ));
            }
            if p.parent
                .and_then(|id| self.part(id))
                .is_some_and(|q| matches!(q.role, Role::Eye | Role::Grip))
            {
                return Err(problem(
                    "covers a working surface: choose a plate or the anchor",
                ));
            }
        }
        let count = |role| self.parts.iter().filter(|p| p.role == role).count();
        if count(Role::Anchor) != 1 {
            return Err("Invalid roots: keep exactly one anchored part".into());
        }
        if count(Role::Grip) > 1
            || self.action != Action::Display && (count(Role::Grip) != 1 || count(Role::Eye) != 1)
        {
            return Err(
                "Active action: attach one eye and one sliding grip, or choose Display".into(),
            );
        }
        if !(20..=480).contains(&self.range)
            || !(12..=100).contains(&self.habitat.gap)
            || self.habitat.shift.unsigned_abs() > 60
            || !(8..=32).contains(&self.habitat.target)
        {
            return Err("Invalid habitat: use range 20 to 480, gap 12 to 100, shift within 60 and target 8 to 32".into());
        }
        Ok(())
    }
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty()
        && s.trim() == s
        && s.chars().count() <= 40
        && !s.chars().any(char::is_control)
}
