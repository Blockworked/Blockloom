//! What a growth puts in the scene beside the ground: buildings from
//! prefabs, water, rivers and ways, each hung off the generator's actor.
//!
//! Every one has a key that the same seed always gives it, and its actors'
//! ids come from that key, so two growths of a seed are the same scene down
//! to the last id. One that was moved, changed or deleted since it was made
//! is yours from then on.

use super::ground::Line;
use super::{Form, Made, Place, Report, Space, Worldgen};
use crate::components::ActorComponent;
use crate::corridor::{Corridor, Preset, ground as bedding, shelf, source_key};
use crate::material::Tilemap;
use crate::physics::cook::{content_key, load::load_mesh};
use crate::physics::ids::{ColliderId, ComponentId, ConstraintId};
use crate::physics::spec::{ColliderShape, ColliderSpec};
use crate::prefab::{self, Member};
use crate::project::Actor;
use crate::resources::{ResourceIndex, ResourceRef};
use crate::scene::{Placement, Visual};
use crate::water::{WaterKind, WaterSpec};
use blockloom_worldgen::graph::Site;
use blockloom_worldgen::graph::prefab::{Prefab, Prefabs, paths};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// A box in metres, lowest corner first.
type Bounds = [glam::Vec3; 2];

fn over(bounds: &mut Option<Bounds>, p: glam::Vec3) {
    let b = bounds.get_or_insert([p; 2]);
    *b = [b[0].min(p), b[1].max(p)];
}

/// The box a prefab stands in, in its root's own space.
pub fn footprint(dir: Option<&Path>, members: &[Member]) -> Option<Bounds> {
    let root = Space::of(&members.first()?.actor.placement());
    let mut out = None;
    for member in members {
        let Some(mut own) = member.actor.visual().and_then(|v| extent(dir, v)) else {
            continue;
        };
        let at = member.actor.placement();
        let stretch = glam::Vec3::from(at.stretch);
        own = own.map(|p| p * stretch);
        let space = Space::of(&at);
        for k in 0..8 {
            let pick = |bit: usize, a: usize| own[(k >> bit) & 1][a];
            let corner = glam::Vec3::new(pick(0, 0), pick(1, 1), pick(2, 2));
            let world = space.at + space.turn * (corner * space.scale);
            let mut local = root.inward(world.to_array());
            if member.id.is_empty() {
                // The root's own size counts whatever it is placed at.
                local = corner;
            }
            over(
                &mut out,
                local
                    * if member.id.is_empty() {
                        root.scale
                    } else {
                        1.0
                    },
            );
        }
    }
    out
}

/// How far a look reaches around its actor.
fn extent(dir: Option<&Path>, visual: &Visual) -> Option<Bounds> {
    let half = |x: f32, y: f32, z: f32| {
        let h = glam::Vec3::new(x, y, z);
        Some([-h, h])
    };
    match visual {
        Visual::Cuboid {
            size: [x, y, z], ..
        } => half(x / 2.0, y / 2.0, z / 2.0),
        Visual::Sphere { radius, .. } => half(*radius, *radius, *radius),
        Visual::Capsule { radius, height, .. } => half(*radius, height / 2.0 + radius, *radius),
        Visual::Plane { size: [x, z], .. } => half(x / 2.0, 0.0, z / 2.0),
        Visual::Rect { size: [x, y], .. } | Visual::Image { size: [x, y], .. } => {
            half(x / 2.0, y / 2.0, 0.0)
        }
        Visual::Circle { radius, .. } => half(*radius, *radius, 0.0),
        Visual::Model { path, scale, .. } => {
            let read = || {
                let full = crate::assets::resolve(dir?, path)?;
                let bytes = crate::vfs::read(&full).ok()?;
                let mesh = load_mesh(path, &bytes, &|_| None).ok()?;
                let mut out = None;
                for p in &mesh.positions {
                    over(&mut out, glam::Vec3::from(*p) * glam::Vec3::from(*scale));
                }
                out
            };
            read().or_else(|| half(scale[0] / 2.0, scale[1] / 2.0, scale[2] / 2.0))
        }
        Visual::Tilemap { tilemap } => {
            let [x, y] = tilemap.size();
            half(x / 2.0, y / 2.0, 0.0)
        }
    }
}

/// How a scene's own space lies along a graph's steps.
#[derive(Clone, Copy)]
struct Along {
    /// Lengths of a step across, up and along.
    step: [f32; 3],
    /// Seen from above on a flat map, where the graph's Z runs down it.
    above: bool,
}

/// The prefabs a graph names, as the room each takes.
pub(super) fn prefabs(dir: Option<&Path>, text: &str, metres: f32) -> Result<Prefabs, String> {
    rooms(dir, &paths(text), metres)
}

/// The prefabs a graph names, as the tiles each takes.
pub(super) fn prefabs_on(
    dir: Option<&Path>,
    text: &str,
    spec: &Worldgen,
    map: &Tilemap,
) -> Result<Prefabs, String> {
    let [across, up] = map.tile_size;
    let along = Along {
        step: [across, up, 1.0],
        above: spec.form == Form::Above,
    };
    rooms_along(dir, &paths(text), along)
}

/// Prefabs as the room each takes, in steps of `metres`.
pub fn rooms(dir: Option<&Path>, paths: &[String], metres: f32) -> Result<Prefabs, String> {
    let along = Along {
        step: [metres; 3],
        above: false,
    };
    rooms_along(dir, paths, along)
}

fn rooms_along(dir: Option<&Path>, paths: &[String], along: Along) -> Result<Prefabs, String> {
    let mut out = Prefabs::new();
    for path in paths {
        let dir = dir.ok_or("Save the project first: a prefab is a file in it")?;
        if !prefab::is_prefab(path) {
            return Err(format!(
                "{path} is made of cubes: name a .blockprefab for a world without them"
            ));
        }
        let members = prefab::read_members(dir, path)?;
        let [lo, hi] = footprint(Some(dir), &members)
            .ok_or_else(|| format!("{path} has nothing to see, so nowhere to stand"))?;
        let step = glam::Vec3::from(along.step);
        let (mut lo, mut hi) = (lo / step, hi / step);
        if along.above {
            (lo, hi) = (glam::vec3(lo.x, 0.0, -hi.y), glam::vec3(hi.x, 0.0, -lo.y));
        }
        let bytes = serde_json::to_vec(&members.iter().map(|m| &m.actor).collect::<Vec<_>>())
            .map_err(|e| e.to_string())?;
        // Whole graph steps around its anchor, each a step wide.
        let solid = Prefab::solid(
            lo.to_array().map(|v| ((v + 0.499).round() as i32).min(0)),
            hi.to_array().map(|v| ((v - 0.499).round() as i32).max(0)),
            &bytes,
        );
        let solid = solid.map_err(|e| format!("{path}: {e}"))?;
        out.insert(path.clone(), std::sync::Arc::new(solid));
    }
    Ok(out)
}

/// Every corridor hung off the generator's actor by hand, over its land.
pub(super) fn authored(place: &Place, owner: &Actor) -> Result<Vec<Line>, String> {
    let mine: HashSet<&str> = owner
        .components
        .worldgen()
        .and_then(|w| w.grown.as_deref())
        .into_iter()
        .flat_map(|g| &g.made)
        .filter(|m| !m.yours)
        .flat_map(|m| m.actors.iter().map(String::as_str))
        .collect();
    let space = Space::of(&owner.placement());
    let mut out = Vec::new();
    for actor in place.actors {
        let Some(corridor) = actor.components.corridor() else {
            continue;
        };
        if actor.parent() != Some(owner.id.as_str()) || mine.contains(actor.id.as_str()) {
            continue;
        }
        let at = space.within(&actor.placement());
        let profile = &corridor.source.profile;
        let preset = Preset::ALL.into_iter().find(|p| p.profile() == *profile);
        let beds = preset.map_or_else(
            || {
                vec![bedding::Bed {
                    rule: crate::corridor::kernel::FootprintRule {
                        half: None,
                        fade: 6.0,
                        height: -0.15,
                    },
                    fill: 2.5,
                }]
            },
            bedding::beds,
        );
        let named = (actor.id.clone(), actor.name.clone());
        out.push(Line::new(named, corridor.source.clone(), at, &beds)?);
    }
    Ok(out)
}

/// One thing to have in the scene.
struct Wanted {
    key: String,
    actors: Vec<Actor>,
}

/// The most prefabs a graph's objects stand in one world.
const MAX_THINGS: usize = 2000;

/// One object where it stands.
pub(super) struct Standing {
    /// What tells it from the others of its name: the same whenever the same
    /// seed grows.
    pub key: Vec<f64>,
    /// Metres from the actor.
    pub at: [f64; 3],
    /// Of a whole turn.
    pub turn: f32,
    pub scale: f32,
}

/// Collects what a growth makes, then settles it with what is there.
pub(super) struct Maker<'a> {
    place: &'a Place<'a>,
    owner: &'a Actor,
    space: Space,
    metres: f32,
    before: &'a [Made],
    index: Option<ResourceIndex>,
    members: BTreeMap<String, Vec<Member>>,
    want: Vec<Wanted>,
    /// Objects stood so far.
    stood: usize,
    files: Vec<(String, Vec<u8>)>,
}

/// What an actor is, for telling whether anyone changed it. Its name and the
/// ids of its parts say nothing: a scene renames and numbers them itself.
///
/// A part of a prefab is where it stands and what was changed on it, because
/// everything else is the prefab's and follows its file.
fn sum(actor: &Actor) -> String {
    let text = match prefab::link(actor) {
        Some(link) => {
            let changed = link.overrides.iter();
            let changed: Vec<&String> = changed.filter(|o| prefab::removed(o).is_none()).collect();
            serde_json::to_vec(&(
                actor.placement(),
                actor.parent(),
                &link.member,
                &link.instance,
                changed,
            ))
        }
        None => {
            let mut plain = actor.clone();
            plain.name.clear();
            steady(&mut plain, None);
            serde_json::to_vec(&plain)
        }
    };
    let mut sum = content_key(&[b"grown", &text.unwrap_or_default()]);
    sum.truncate(12);
    sum
}

/// The actors of a scene by what they belong to, for settling with them.
struct There<'a> {
    dir: Option<&'a Path>,
    actors: HashMap<&'a str, &'a Actor>,
    /// By the root of the prefab copy they are part of.
    parts: HashMap<&'a str, Vec<&'a Actor>>,
    /// By the actor they hang off.
    hung: HashMap<&'a str, Vec<&'a Actor>>,
}

impl<'a> There<'a> {
    fn of(place: &Place<'a>) -> Self {
        let mut out = Self {
            dir: place.dir,
            actors: HashMap::new(),
            parts: HashMap::new(),
            hung: HashMap::new(),
        };
        for actor in place.actors {
            out.actors.insert(actor.id.as_str(), actor);
            if let Some(parent) = actor.parent() {
                out.hung.entry(parent).or_default().push(actor);
            }
            if let Some(link) = prefab::link(actor).filter(|l| !l.instance.is_empty()) {
                let part = out.parts.entry(link.instance.as_str());
                part.or_default().push(actor);
            }
        }
        out
    }

    /// Every actor that one grown thing is now, with any its prefab gained.
    fn all(&self, was: &'a Made) -> HashSet<&'a str> {
        let parts = was
            .actors
            .first()
            .and_then(|id| self.parts.get(id.as_str()));
        let gained = parts.into_iter().flatten().map(|a| a.id.as_str());
        let listed = was.actors.iter().map(String::as_str);
        listed.chain(gained).collect()
    }

    /// Whether a copy lacks a part that its prefab has.
    fn lacks(&self, link: &prefab::PrefabLink) -> bool {
        let mut removed = link.overrides.iter().filter_map(|o| prefab::removed(o));
        let Some(first) = removed.next() else {
            return false;
        };
        let read = self.dir.map(|d| prefab::read_members(d, &link.source.path));
        let Some(Ok(members)) = read else {
            return true;
        };
        let has = |member: &str| members.iter().any(|m| m.id == member);
        has(first) || removed.any(has)
    }

    /// Whether anyone moved, changed or deleted a thing since it was made, or
    /// hung something of their own off it.
    fn touched(&self, was: &'a Made) -> bool {
        let Some(root) = was
            .actors
            .first()
            .and_then(|id| self.actors.get(id.as_str()))
        else {
            return true;
        };
        // A prefab that lost a part takes it from its copies, so a part that
        // is gone was deleted by hand only while the file still has it.
        let copy = prefab::link(root);
        if copy.is_some_and(|link| self.lacks(link)) {
            return true;
        }
        let same = |(id, sum_then): (&String, &String)| match self.actors.get(id.as_str()) {
            Some(now) => sum(now) == *sum_then,
            None => copy.is_some(),
        };
        if was.actors.len() != was.sums.len() || !was.actors.iter().zip(&was.sums).all(same) {
            return true;
        }
        let all = self.all(was);
        let hung = all.iter().filter_map(|id| self.hung.get(id)).flatten();
        hung.into_iter().any(|a| !all.contains(a.id.as_str()))
    }
}

/// Gives every part of an actor an id that follows its own, where a copy
/// would be given a random one. A prefab's parts keep the ids of its file,
/// which opening the project would give them anyway.
fn steady(actor: &mut Actor, file: Option<&Actor>) {
    let own = actor.id.clone();
    let named = |n: usize| content_key(&[b"grown part", own.as_bytes(), &n.to_le_bytes()]);
    let physical = |c: &&ActorComponent| {
        matches!(
            c,
            ActorComponent::Collider { .. }
                | ActorComponent::Rigidbody { .. }
                | ActorComponent::Constraint { .. }
        )
    };
    let mut filed = file.map(|f| f.components.iter().filter(physical));
    for (n, component) in actor.components.iter_mut().enumerate() {
        if physical(&&*component)
            && let Some(theirs) = filed.as_mut().and_then(Iterator::next)
        {
            *component = theirs.clone();
            continue;
        }
        match component {
            ActorComponent::Collider { collider } => collider.id = ColliderId(named(n)),
            ActorComponent::Rigidbody { rigidbody } => rigidbody.id = ComponentId(named(n)),
            ActorComponent::Constraint { constraint } => constraint.id = ConstraintId(named(n)),
            ActorComponent::EncounterZone { zone_id, .. } => *zone_id = named(n),
            ActorComponent::Water { water } => water.normalize(),
            ActorComponent::Corridor { corridor } => corridor.normalize(),
            _ => {}
        }
    }
}

impl<'a> Maker<'a> {
    pub fn new(place: &'a Place<'a>, owner: &'a Actor, spec: &'a Worldgen) -> Self {
        Self {
            place,
            owner,
            space: Space::of(&owner.placement()),
            metres: spec.metres,
            before: spec.grown.as_deref().map_or(&[], |g| &g.made),
            index: None,
            members: BTreeMap::new(),
            want: Vec::new(),
            stood: 0,
            files: Vec::new(),
        }
    }

    fn id(&self, key: &str, part: usize) -> String {
        content_key(&[
            b"grown actor",
            self.owner.id.as_bytes(),
            key.as_bytes(),
            &part.to_le_bytes(),
        ])
    }

    /// Wants one actor of its own, hung off the generator.
    fn one(&mut self, key: String, mut actor: Actor) {
        actor.components.set_parent(&self.owner.id);
        steady(&mut actor, None);
        self.want.push(Wanted {
            key,
            actors: vec![actor],
        });
    }

    /// Reads a prefab's actors, once.
    fn read(&mut self, path: &str) -> Result<(), String> {
        let dir = self.place.dir.ok_or("Save the project first")?;
        if !self.members.contains_key(path) {
            let read = prefab::read_members(dir, path)?;
            self.members.insert(path.to_string(), read);
        }
        self.index.get_or_insert_with(|| ResourceIndex::load(dir));
        Ok(())
    }

    /// The prefab an object's name means: its path, or the one called that.
    fn called(&mut self, name: &str) -> Option<String> {
        let dir = self.place.dir?;
        if prefab::is_prefab(name) {
            return Some(name.to_string());
        }
        let index = self.index.get_or_insert_with(|| ResourceIndex::load(dir));
        let stem = |path: &str| {
            let file = path.rsplit('/').next().unwrap_or(path);
            file.rsplit_once('.').map(|(stem, _)| stem.to_string())
        };
        let found = index.resources.keys().find(|path| {
            prefab::is_prefab(path) && stem(path).is_some_and(|s| super::names::same(&s, name))
        });
        found.cloned().or_else(|| {
            let guess = format!("assets/{name}.{}", prefab::EXTENSION);
            let there = crate::assets::resolve(dir, &guess);
            there
                .is_some_and(|p| crate::vfs::is_file(&p))
                .then_some(guess)
        })
    }

    /// A copy of a prefab that hangs off the generator, `at` metres from it.
    fn stand(
        &self,
        path: &str,
        key: &str,
        at: [f64; 3],
        turn: glam::Quat,
        scale: f32,
    ) -> Vec<Actor> {
        let index = self.index.as_ref().expect("read before it is stood");
        let known = index.resources.get(path);
        let source = ResourceRef {
            id: known.map_or_else(String::new, |r| r.id.clone()),
            path: path.to_string(),
        };
        let mut part = 0;
        let mut actors = prefab::instantiate(&self.members[path], &source, || {
            part += 1;
            self.id(key, part)
        });
        for (actor, member) in actors.iter_mut().zip(&self.members[path]) {
            steady(actor, Some(&member.actor));
        }
        settle_at(&mut actors, &self.space, at, turn, scale);
        // Its link comes last, where an instance's is kept.
        let link = actors[0].components.get("Prefab").cloned();
        actors[0].components.remove("Prefab");
        actors[0].components.set_parent(&self.owner.id);
        link.map(|link| actors[0].components.insert(link));
        actors
    }

    /// Stands every object of one name as the prefab it means, and answers
    /// how many, or none where there is no such prefab.
    pub fn things(
        &mut self,
        name: &str,
        all: impl Iterator<Item = Standing>,
        report: &mut Report,
    ) -> Result<Option<usize>, String> {
        let Some(path) = self.called(name) else {
            if all.count() > 0 {
                report.notes.push(format!(
                    "Nothing is called {name}: save a prefab by that name for it."
                ));
            }
            return Ok(None);
        };
        self.read(&path)?;
        let (mut stood, mut left) = (0, 0);
        for one in all {
            if self.stood >= MAX_THINGS {
                left += 1;
                continue;
            }
            let spot: Vec<String> = one.key.iter().map(|v| format!("{v:.1}")).collect();
            let key = format!("thing/{path}/{}", spot.join("/"));
            let turn = glam::Quat::from_rotation_y(one.turn * std::f32::consts::TAU);
            let at = [one.at[0], one.at[1], one.at[2] + self.over(&path)];
            let actors = self.stand(&path, &key, at, turn, one.scale);
            self.want.push(Wanted { key, actors });
            self.stood += 1;
            stood += 1;
        }
        if left > 0 {
            report.notes.push(format!(
                "{left} {name} are left out: a world stands {MAX_THINGS} prefabs at most."
            ));
        }
        Ok(Some(stood))
    }

    /// A stretch of solid ground: what it looks like and collides as, by its
    /// file, with its corner `at` metres from the generator.
    pub fn ground(&mut self, key: String, name: &str, file: (String, Vec<u8>), at: [f64; 3]) {
        let mut actor = Actor::blank(name, crate::scene::Mode::ThreeD);
        actor.id = self.id(&key, 0);
        bare(&mut actor);
        actor
            .components
            .set_placement(self.space.place(at, glam::Quat::IDENTITY, 1.0));
        actor.components.set_visual(Visual::Model {
            path: file.0.clone(),
            tint: "#808080".into(),
            scale: [1.0; 3],
            animation: String::new(),
        });
        let mut collider = ColliderSpec::new(ColliderShape::TriangleMesh {
            mesh: file.0.clone(),
        });
        // A model is drawn turned to face the way its actor does.
        collider.rotation = [0.0, 180.0, 0.0];
        actor
            .components
            .insert(ActorComponent::Collider { collider });
        self.files.push(file);
        self.one(key, actor);
    }

    /// Stands a structure's prefabs with their anchor `up` metres over the
    /// generator.
    pub fn building(&mut self, key: &str, site: &Site, anchor: i64, up: f64) -> Result<(), String> {
        let spec = self
            .owner
            .components
            .worldgen()
            .expect("only a generator grows");
        for (n, piece) in site.built.iter().enumerate() {
            self.read(&piece.file)?;
            let key = match n {
                0 => format!("building/{key}"),
                n => format!("building/{key}/{n}"),
            };
            let [x, z] = spec.spot_of([piece.at[0] as f64, piece.at[2] as f64]);
            let y = up + (piece.at[1] - anchor) as f64 * f64::from(self.metres);
            let yaw = f32::from(piece.turns) * std::f32::consts::FRAC_PI_2;
            let turn = glam::Quat::from_rotation_y(yaw);
            let actors = self.stand(&piece.file, &key, [x, y, z], turn, 1.0);
            self.want.push(Wanted { key, actors });
        }
        Ok(())
    }

    /// How far in front of the generator a prefab is drawn: on a flat map its
    /// own place in the order, or right over the tiles.
    fn over(&self, path: &str) -> f64 {
        let spec = self.owner.components.worldgen();
        if !spec.is_some_and(|w| matches!(w.form, Form::Side | Form::Above)) {
            return 0.0;
        }
        match self.members[path][0].actor.placement().position[2] {
            0.0 => 1.0,
            own => own.into(),
        }
    }

    /// Stands a structure's prefab on a flat map.
    pub fn flat(
        &mut self,
        path: &str,
        key: String,
        [x, y]: [f64; 2],
        turns: u8,
    ) -> Result<(), String> {
        self.read(path)?;
        let turn = f32::from(turns) * std::f32::consts::FRAC_PI_2;
        let turn = glam::Quat::from_rotation_z(turn);
        let actors = self.stand(path, &key, [x, y, self.over(path)], turn, 1.0);
        self.want.push(Wanted { key, actors });
        Ok(())
    }

    /// Standing water at one height.
    pub fn lake(&mut self, level: f64, lo: [f64; 2], hi: [f64; 2], sea: bool) {
        let size = [0, 1].map(|a| (hi[a] - lo[a] + 2.0) as f32);
        let middle = [0, 1].map(|a| (hi[a] + lo[a]) / 2.0);
        let key = format!("water/{level:.1}");
        let mut water = WaterSpec {
            kind: if sea {
                WaterKind::Ocean
            } else {
                WaterKind::Lake
            },
            size,
            depth: 24.0,
            ..WaterSpec::default()
        };
        if !sea {
            // A pond doesn't carry a swell.
            water.waves.amplitude = 0.06;
            water.waves.wavelength = 5.0;
        }
        let mut actor = Actor::blank(if sea { "Sea" } else { "Lake" }, crate::scene::Mode::ThreeD);
        actor.id = self.id(&key, 0);
        bare(&mut actor);
        let at = self
            .space
            .place([middle[0], level, middle[1]], glam::Quat::IDENTITY, 1.0);
        actor.components.set_placement(at);
        actor.components.insert(ActorComponent::Water { water });
        self.one(key, actor);
    }

    /// A river or a way, baked.
    pub fn corridor(&mut self, line: Line) -> Result<(), String> {
        let mut source = line.source;
        // Its actor stands at its start, so it can be found and moved.
        let start = source.path.knots[0].at;
        for knot in &mut source.path.knots {
            knot.at = [0, 1, 2].map(|a| knot.at[a] - start[a]);
        }
        source.normalize();
        let solid = source.profile.strips.iter().any(|s| s.solid);
        let inputs = self
            .place
            .dir
            .map(|dir| shelf::inputs(dir, &source))
            .transpose()
            .map_err(|t| t.message)?
            .unwrap_or_default();
        let made = shelf::baked(&source, &inputs).map_err(|t| t.message);
        let (mut baked, files) = made.map_err(|why| format!("{}: {why}", line.name))?;
        baked.source_key = source_key(&source);
        self.files.extend(files);
        let mut actor = Actor::blank(&line.name, crate::scene::Mode::ThreeD);
        actor.id = self.id(&line.key, 0);
        bare(&mut actor);
        let at = self
            .space
            .place(start.map(f64::from), glam::Quat::IDENTITY, 1.0);
        actor.components.set_placement(at);
        actor.components.insert(ActorComponent::Corridor {
            corridor: Box::new(Corridor {
                source,
                baked: Some(baked),
                ..Corridor::default()
            }),
        });
        if solid {
            actor.components.insert(ActorComponent::Collider {
                collider: ColliderSpec::new(ColliderShape::Corridor),
            });
        }
        self.one(line.key, actor);
        Ok(())
    }

    /// Settles what is wanted with what the last growth left and anyone did
    /// to it since. `made` gets the new receipt.
    pub fn finish(self, made: &mut Vec<Made>) -> super::Growth {
        let there = There::of(self.place);
        let mut growth = super::Growth {
            files: self.files,
            ..Default::default()
        };
        let mut want: BTreeMap<String, Vec<Actor>> =
            self.want.into_iter().map(|w| (w.key, w.actors)).collect();
        for was in self.before {
            if was.yours || there.touched(was) {
                want.remove(&was.key);
                made.push(Made {
                    yours: true,
                    ..was.clone()
                });
                continue;
            }
            let now = want.get(&was.key).map_or(&[][..], Vec::as_slice);
            let mut gone = there.all(was);
            now.iter().for_each(|a| {
                gone.remove(a.id.as_str());
            });
            growth.gone.extend(gone.into_iter().map(str::to_string));
        }
        growth.gone.sort();
        for (key, actors) in want {
            made.push(Made {
                key,
                actors: actors.iter().map(|a| a.id.clone()).collect(),
                sums: actors.iter().map(sum).collect(),
                yours: false,
            });
            growth.actors.extend(actors);
        }
        growth
    }
}

/// Leaves an actor that is its own component and nothing else.
fn bare(actor: &mut Actor) {
    for name in ["Look", "Body", "Rigidbody", "Collider"] {
        actor.components.remove(name);
    }
}

/// Moves a prefab's actors so its root stands at a spot, the others with it.
fn settle_at(actors: &mut [Actor], space: &Space, at: [f64; 3], turn: glam::Quat, scale: f32) {
    let was = Space::of(&actors[0].placement());
    let own = actors[0].placement();
    let to = {
        // The root keeps the turn and size it was saved with.
        let spun = space.place(at, turn, own.scale * scale);
        let turn = Space::of(&spun).turn * was.turn;
        let (x, y, z) = turn.to_euler(glam::EulerRot::XYZ);
        Placement {
            rotation: [x, y, z].map(|v| (v.to_degrees() * 1e4).round() / 1e4),
            stretch: own.stretch,
            ..spun
        }
    };
    let now = Space::of(&to);
    let by = now.turn * was.turn.inverse();
    let grow = now.scale / was.scale.max(1e-6);
    for actor in actors.iter_mut().skip(1) {
        let p = actor.placement();
        let from = Space::of(&p);
        let turn = by * from.turn;
        let (x, y, z) = turn.to_euler(glam::EulerRot::XYZ);
        actor.components.set_placement(Placement {
            position: (now.at + by * ((from.at - was.at) * grow)).to_array(),
            rotation: [x, y, z].map(|v| (v.to_degrees() * 1e4).round() / 1e4),
            scale: p.scale * grow,
            stretch: p.stretch,
        });
    }
    actors[0].components.set_placement(to);
}
