//! The `Captured` component: a receipt of what was adopted from a capture of
//! a real place (see `blockloom-capture`), on the actor its pieces hang off.
//!
//! Pieces are ordinary actors. The receipt says what each part of one was
//! when it was made, so adopting the capture again brings what is new to the
//! parts nobody touched and leaves the ones somebody did. A piece the shots
//! didn't see this time stays: not seen isn't gone.
//!
//! Only an editor reads it. [`strip`] takes it out of a game, so what a game
//! carries doesn't say where it came from.

use crate::components::{ActorComponent, Components};
use crate::physics::cook::content_key;
use crate::physics::ids::{ColliderId, ComponentId};
use crate::project::{Actor, Project, Scene};
use crate::scene::Mode;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// What a capture's own document is saved as, under `references/`.
pub const EXTENSION: &str = "blockcapture";
/// Where captures are kept in a project, beside their raw files.
pub const DIR: &str = "references/captures";
/// Where the textures of adopted pieces are.
pub const TEXTURES: &str = "assets/captured";

/// One piece that was put in the scene.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Made {
    /// What the capture calls it.
    pub key: String,
    /// Its actor.
    pub actor: String,
    /// What each of its components was, by name.
    pub parts: BTreeMap<String, String>,
    /// The last time it was adopted, the shots didn't see it.
    pub unseen: bool,
}

/// What came of a capture in this scene.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct Captured {
    /// The capture's document.
    pub capture: String,
    /// Which revision of it was adopted.
    pub revision: u64,
    #[schema(skip)]
    pub made: Vec<Made>,
}

/// A piece as the capture would have it now.
#[derive(Debug, Clone)]
pub struct Wanted {
    pub key: String,
    /// Whole, but for its id and what it hangs off.
    pub actor: Actor,
}

/// What adopting comes to, before anything changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Added,
    /// Parts of it are new and nobody had touched them.
    Updated,
    /// Somebody changed parts of it, which stay as they are.
    Merged,
    Same,
    /// Somebody deleted it from the scene, so it stays out.
    Deleted,
    /// Its author left it out of the capture, so its actor goes.
    Removed,
    /// Left out of the capture, but somebody changed it, so it stays.
    Kept,
    /// The shots didn't see it this time, so it stays as it was.
    Unseen,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub key: String,
    pub name: String,
    pub change: Change,
    /// The components that stay as somebody changed them.
    pub yours: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Settled {
    pub lines: Vec<Line>,
    /// New ones and changed ones, whole.
    pub actors: Vec<Actor>,
    /// Ids that leave the scene.
    pub gone: Vec<String>,
    /// The new receipt. Parts that were set are named with nothing said of
    /// them until [`Settled::apply`] has seen how the scene keeps them.
    made: Vec<Made>,
    set: HashMap<String, BTreeSet<String>>,
}

/// What an actor's components of one name are, for telling whether anybody
/// changed them.
fn sum(actor: &Actor, name: &str) -> Option<String> {
    let own: Vec<_> = actor
        .components
        .iter()
        .filter(|c| c.name() == name)
        .collect();
    if own.is_empty() {
        return None;
    }
    let text = serde_json::to_vec(&own).unwrap_or_default();
    let mut sum = content_key(&[b"captured", &text]);
    sum.truncate(12);
    Some(sum)
}

fn names(actor: &Actor) -> BTreeSet<String> {
    actor
        .components
        .iter()
        .map(|c| c.name().to_string())
        .filter(|name| name != "Parent")
        .collect()
}

/// Puts one actor's components of a name on another, or takes them off.
fn give(to: &mut Actor, from: &Actor, name: &str) {
    let mut all: Vec<ActorComponent> = to.components.iter().cloned().collect();
    let at = all
        .iter()
        .position(|c| c.name() == name)
        .unwrap_or(all.len());
    all.retain(|c| c.name() != name);
    let at = at.min(all.len());
    let new = from.components.iter().filter(|c| c.name() == name).cloned();
    all.splice(at..at, new);
    to.components = Components(all);
}

/// Ids that are the same every time it is adopted.
fn steady(actor: &mut Actor, owner: &str, key: &str) {
    actor.id = content_key(&[b"captured actor", owner.as_bytes(), key.as_bytes()]);
    let own = actor.id.clone();
    let named = |n: usize| content_key(&[b"captured part", own.as_bytes(), &n.to_le_bytes()]);
    for (n, component) in actor.components.iter_mut().enumerate() {
        match component {
            ActorComponent::Collider { collider } => collider.id = ColliderId(named(n)),
            ActorComponent::Rigidbody { rigidbody } => rigidbody.id = ComponentId(named(n)),
            _ => {}
        }
    }
}

/// Settles what a capture has now with what is in the scene. `out` are
/// pieces its author left out of it, and `again` ones to have back just as
/// the capture has them, whatever was done to them here.
pub fn settle(
    actors: &[Actor],
    owner: &Actor,
    wanted: Vec<Wanted>,
    out: &BTreeSet<String>,
    again: &BTreeSet<String>,
) -> Settled {
    let there: HashMap<&str, &Actor> = actors.iter().map(|a| (a.id.as_str(), a)).collect();
    let before = owner.components.captured().map_or(&[][..], |c| &c.made);
    let mut settled = Settled::default();
    let mut left: BTreeMap<&str, &Made> = before.iter().map(|m| (m.key.as_str(), m)).collect();
    // In the shape the scene is saved in, or they would seem to differ.
    let mut shaped = Scene::new("", Mode::ThreeD);
    let mut keys = Vec::new();
    for Wanted { key, mut actor } in wanted {
        steady(&mut actor, &owner.id, &key);
        shaped.actors.push(actor);
        keys.push(key);
    }
    shaped.normalize();
    for (key, mut actor) in keys.into_iter().zip(shaped.actors) {
        actor.components.set_parent(&owner.id);
        let was = left.remove(key.as_str());
        let fresh = again.contains(&key);
        let mut made = Made {
            key: key.clone(),
            actor: actor.id.clone(),
            ..Made::default()
        };
        let mut line = Line {
            key,
            name: actor.name.clone(),
            change: Change::Added,
            yours: vec![],
        };
        let mut set = names(&actor);
        match was.map(|was| (was, there.get(was.actor.as_str()))) {
            Some((was, None)) if !fresh => {
                line.change = Change::Deleted;
                made = Made {
                    unseen: false,
                    ..was.clone()
                };
                set.clear();
            }
            Some((was, Some(now))) => {
                made.actor.clone_from(&was.actor);
                let mut next = (*now).clone();
                let mut changed = false;
                let every: BTreeSet<String> =
                    was.parts.keys().cloned().chain(names(&actor)).collect();
                set.clear();
                for name in every {
                    let own = sum(now, &name);
                    let touched = match was.parts.get(&name) {
                        Some(then) => own.as_ref() != Some(then),
                        // A part it never had, and somebody added one.
                        None => own.is_some(),
                    };
                    if touched && !fresh {
                        line.yours.push(name.clone());
                        // It stays theirs, whatever comes later.
                        let then = was.parts.get(&name).cloned().unwrap_or_default();
                        made.parts.insert(name, then);
                        continue;
                    }
                    changed |= own != sum(&actor, &name);
                    give(&mut next, &actor, &name);
                    set.insert(name);
                }
                line.name.clone_from(&next.name);
                line.change = match (changed, line.yours.is_empty()) {
                    (_, false) => Change::Merged,
                    (true, true) => Change::Updated,
                    (false, true) => Change::Same,
                };
                if changed {
                    settled.actors.push(next);
                }
            }
            _ => settled.actors.push(actor),
        }
        settled.set.insert(made.key.clone(), set);
        settled.lines.push(line);
        settled.made.push(made);
    }
    for was in left.into_values() {
        let now = there.get(was.actor.as_str());
        let mut line = Line {
            key: was.key.clone(),
            name: now.map_or_else(|| was.key.clone(), |a| a.name.clone()),
            change: Change::Unseen,
            yours: vec![],
        };
        if out.contains(&was.key) {
            let Some(now) = now else { continue };
            let touched = names(now) != was.parts.keys().cloned().collect()
                || was
                    .parts
                    .iter()
                    .any(|(name, then)| sum(now, name).as_ref() != Some(then))
                || actors
                    .iter()
                    .any(|a| a.parent() == Some(was.actor.as_str()));
            if !touched || again.contains(&was.key) {
                line.change = Change::Removed;
                settled.gone.push(was.actor.clone());
                settled.lines.push(line);
                continue;
            }
            line.change = Change::Kept;
        } else if now.is_none() {
            line.change = Change::Deleted;
        }
        settled.lines.push(line);
        settled.made.push(Made {
            unseen: true,
            ..was.clone()
        });
    }
    settled
}

impl Settled {
    pub fn changes(&self) -> bool {
        !self.actors.is_empty() || !self.gone.is_empty()
    }

    /// Makes it so, and writes the receipt on the owner.
    pub fn apply(self, scene: &mut Scene, owner: &str, capture: &str, revision: u64) {
        let actors = &mut scene.actors;
        actors.retain(|a| !self.gone.contains(&a.id));
        for actor in self.actors {
            match actors.iter_mut().find(|a| a.id == actor.id) {
                Some(there) => *there = actor,
                None => {
                    let mut actor = actor;
                    let own = actor.name.clone();
                    let taken = |name: &str| actors.iter().any(|a| a.name == name);
                    let mut names = (2..).map(|n| format!("{own} {n}"));
                    while taken(&actor.name) {
                        actor.name = names.next().unwrap_or_default();
                    }
                    actors.push(actor);
                }
            }
        }
        // The receipt goes by the shape the scene is saved in.
        scene.normalize();
        let actors = &mut scene.actors;
        let mut made = self.made;
        for one in &mut made {
            let Some(actor) = actors.iter().find(|a| a.id == one.actor) else {
                continue;
            };
            for name in self.set.get(&one.key).into_iter().flatten() {
                match sum(actor, name) {
                    Some(sum) => one.parts.insert(name.clone(), sum),
                    None => one.parts.remove(name),
                };
            }
        }
        if let Some(owner) = actors.iter_mut().find(|a| a.id == owner) {
            owner.components.insert(ActorComponent::Captured {
                captured: Box::new(Captured {
                    capture: capture.into(),
                    revision,
                    made,
                }),
            });
        }
    }
}

/// Takes every receipt out of a project that leaves its author's hands.
pub fn strip(project: &mut Project) {
    for actor in project.scenes.iter_mut().flat_map(|s| &mut s.actors) {
        actor.components.remove("Captured");
    }
}

/// Whether what a project has from its captures may be in a game others get:
/// each capture's author said whose it is and that it may be shared.
pub fn may_leave(project: &Project, dir: &Path) -> Result<(), String> {
    for path in used(project) {
        // One that was deleted since can't be asked, and its raw files went
        // with it.
        let Ok(text) = crate::private::text(dir, &path) else {
            continue;
        };
        let capture: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        if capture["leave"]["share"].as_bool() != Some(true) {
            let name = capture["name"].as_str().unwrap_or(&path);
            return Err(format!(
                "What was made from the capture \"{name}\" may not leave this computer yet: in the Captures panel, say that it may be in a game others get, or take its pieces out"
            ));
        }
    }
    Ok(())
}

fn files_in(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() => files_in(&path, out),
            Ok(kind) if kind.is_file() => out.push(path),
            _ => {}
        }
    }
}

/// Files under [`TEXTURES`] that neither `document` nor any prefab, material
/// or other text beside it names: left by pieces that aren't used.
pub fn spare(dir: &Path, document: &str) -> HashSet<PathBuf> {
    let mut made = Vec::new();
    files_in(&dir.join(TEXTURES), &mut made);
    if made.is_empty() {
        return HashSet::new();
    }
    let mut texts = vec![document.to_string()];
    let mut all = Vec::new();
    files_in(&dir.join(crate::project::ASSETS_DIR), &mut all);
    for file in all {
        let ending = file.extension().map(|e| e.to_string_lossy().to_lowercase());
        let text = ending.is_some_and(|e| {
            e.starts_with("block") || matches!(e.as_str(), "json" | "rs" | "py" | "ts" | "gltf")
        });
        if text {
            texts.extend(std::fs::read(&file).map(|t| String::from_utf8_lossy(&t).into_owned()));
        }
    }
    let named = |file: &PathBuf| {
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        texts.iter().any(|t| t.contains(&name))
    };
    made.into_iter().filter(|file| !named(file)).collect()
}

/// Bytes in a row that tell a raw file by.
const WINDOW: usize = 48;
const BASE: u64 = 0x0100_0000_01b3;

/// Looks through a built game for bytes of any raw capture or example of
/// motion. Its assets may hold what was made from them, never them.
pub fn leaks(dir: &Path, built: &Path) -> Result<(), String> {
    let mut raw = Vec::new();
    files_in(&dir.join(DIR), &mut raw);
    files_in(&dir.join(crate::motions::DIR), &mut raw);
    if raw.is_empty() {
        return Ok(());
    }
    let sum = |bytes: &[u8]| {
        bytes.iter().fold(0u64, |h, b| {
            h.wrapping_mul(BASE).wrapping_add(u64::from(*b))
        })
    };
    let mut marks: HashMap<u64, Vec<(Vec<u8>, usize)>> = HashMap::new();
    for (n, file) in raw.iter().enumerate() {
        let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
        // Three places in it, clear of the headers that all files of a kind
        // share, and nothing that is all one byte.
        for part in [3, 5, 7] {
            let at = bytes.len() * part / 9;
            let Some(mark) = bytes.get(at..at + WINDOW) else {
                continue;
            };
            let kinds: HashSet<u8> = mark.iter().copied().collect();
            // Numbers written out have few kinds to begin with.
            let least = if file.starts_with(dir.join(crate::motions::DIR)) {
                8
            } else {
                12
            };
            if kinds.len() > least {
                marks.entry(sum(mark)).or_default().push((mark.to_vec(), n));
            }
        }
    }
    let drop = (0..WINDOW).fold(1u64, |v, _| v.wrapping_mul(BASE));
    let mut shipped = Vec::new();
    files_in(built, &mut shipped);
    for file in shipped {
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        if bytes.len() < WINDOW {
            continue;
        }
        let mut hash = sum(&bytes[..WINDOW]);
        for at in 0..=bytes.len() - WINDOW {
            if at > 0 {
                let (new, old) = (bytes[at + WINDOW - 1], bytes[at - 1]);
                hash = hash
                    .wrapping_mul(BASE)
                    .wrapping_add(u64::from(new))
                    .wrapping_sub(u64::from(old).wrapping_mul(drop));
            }
            let found = marks.get(&hash).into_iter().flatten();
            if let Some((_, n)) = { found }.find(|(mark, _)| bytes[at..at + WINDOW] == mark[..]) {
                return Err(format!(
                    "{} holds the raw capture {}, which may not leave this project: take the copy out of the assets",
                    file.strip_prefix(built).unwrap_or(&file).display(),
                    raw[*n].strip_prefix(dir).unwrap_or(&raw[*n]).display()
                ));
            }
        }
    }
    Ok(())
}

/// The captures a project has something from.
pub fn used(project: &Project) -> BTreeSet<String> {
    project
        .scenes
        .iter()
        .flat_map(|s| &s.actors)
        .filter_map(|a| Some(a.components.captured()?.capture.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Mode, Placement, Visual};

    fn piece(key: &str, wide: f32) -> Wanted {
        let mut actor = Actor::blank(key, Mode::ThreeD);
        actor.components.set_visual(Visual::Cuboid {
            color: "#808080".into(),
            size: [wide, 1.0, 1.0],
        });
        Wanted {
            key: key.into(),
            actor,
        }
    }

    fn adopt(
        scene: &mut Scene,
        wanted: Vec<Wanted>,
        out: &[&str],
        again: &[&str],
    ) -> Vec<(String, Change)> {
        let set = |of: &[&str]| of.iter().map(|k| (*k).to_string()).collect();
        let actors = &scene.actors;
        let settled = settle(actors, &actors[0].clone(), wanted, &set(out), &set(again));
        let lines = settled
            .lines
            .iter()
            .map(|l| (l.key.clone(), l.change))
            .collect();
        let owner = actors[0].id.clone();
        settled.apply(scene, &owner, "references/captures/a/a.blockcapture", 1);
        lines
    }

    fn wide(actors: &[Actor], name: &str) -> f32 {
        let actor = actors.iter().find(|a| a.name == name).unwrap();
        let Some(Visual::Cuboid { size, .. }) = actor.visual() else {
            panic!()
        };
        size[0]
    }

    #[test]
    fn what_somebody_changed_stays_and_the_rest_moves_on() {
        let mut scene = Scene::new("Yard", Mode::ThreeD);
        scene.actors.push(Actor::blank("Shop", Mode::ThreeD));
        let lines = adopt(
            &mut scene,
            vec![piece("crate", 1.0), piece("wall", 4.0), piece("tin", 0.2)],
            &[],
            &[],
        );
        assert!(lines.iter().all(|l| l.1 == Change::Added));
        assert_eq!(scene.actors.len(), 4);
        let ids: Vec<String> = scene.actors.iter().map(|a| a.id.clone()).collect();
        // Nothing new, so nothing happens.
        let lines = adopt(
            &mut scene,
            vec![piece("crate", 1.0), piece("wall", 4.0), piece("tin", 0.2)],
            &[],
            &[],
        );
        assert!(lines.iter().all(|l| l.1 == Change::Same));

        // The crate is moved, the wall is made another color and the tin is
        // deleted.
        let moved = Placement {
            position: [3.0, 0.0, 0.0],
            ..Placement::default()
        };
        scene.actors[1].components.set_placement(moved);
        scene.actors[1].components.insert(ActorComponent::Persist);
        scene.actors[2].components.set_visual(Visual::Cuboid {
            color: "#FF0000".into(),
            size: [4.0, 1.0, 1.0],
        });
        scene.actors.remove(3);
        let next = || {
            vec![
                piece("crate", 1.2),
                piece("wall", 4.4),
                piece("tin", 0.3),
                piece("lamp", 0.5),
            ]
        };
        let lines = adopt(&mut scene, next(), &[], &[]);
        assert_eq!(
            lines.iter().map(|l| l.1).collect::<Vec<_>>(),
            [
                Change::Merged,
                Change::Merged,
                Change::Deleted,
                Change::Added
            ]
        );
        assert_eq!(wide(&scene.actors, "crate"), 1.2);
        assert_eq!(scene.actors[1].placement(), moved);
        assert!(scene.actors[1].components.contains("Persist"));
        assert_eq!(wide(&scene.actors, "wall"), 4.0);
        assert!(scene.actors.iter().all(|a| a.name != "tin"));
        assert_eq!(scene.actors[1].id, ids[1]);

        // Not seen this time: it stays. Asked for again: it is as captured.
        let lines = adopt(&mut scene, vec![piece("wall", 4.4)], &[], &["wall"]);
        assert_eq!(lines[0], ("wall".into(), Change::Updated));
        assert!(lines[1..].contains(&("crate".into(), Change::Unseen)));
        assert_eq!(wide(&scene.actors, "wall"), 4.4);
        assert_eq!(scene.actors.len(), 4);
        let receipt = scene.actors[0].components.captured().unwrap();
        assert!(
            receipt
                .made
                .iter()
                .find(|m| m.key == "crate")
                .unwrap()
                .unseen
        );

        // Left out by its author: it goes, unless somebody worked on it.
        let lines = adopt(
            &mut scene,
            vec![piece("wall", 4.4)],
            &["crate", "lamp"],
            &[],
        );
        assert!(lines.contains(&("crate".into(), Change::Kept)));
        assert!(lines.contains(&("lamp".into(), Change::Removed)));
        assert!(
            scene.actors.iter().any(|a| a.name == "crate")
                && scene.actors.iter().all(|a| a.name != "lamp")
        );
    }
}
