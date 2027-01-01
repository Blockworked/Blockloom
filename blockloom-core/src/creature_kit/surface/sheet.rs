//! Several separate parts in one edition. Each slot keeps its key and function for good.
use super::{loft::Form, *};
use crate::{
    creature_kit::Function,
    physics::ColliderSpec,
    project::{Actor, Project},
    scene::{Mode, Visual},
};

/// What an author calls a slot. Another system finds it by its key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetSlot {
    pub name: String,
    pub function: Function,
}

impl SheetSlot {
    pub(super) fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        if name.is_empty()
            || name != self.name
            || name.chars().count() > 40
            || name.chars().any(char::is_control)
        {
            return Err("Invalid part name: use 1 to 40 characters".into());
        }
        if matches!(self.function, Function::Cargo | Function::Mark) {
            return Err(format!(
                "{name} is not a body part: choose Body, Limb, Support or another worn function"
            ));
        }
        Ok(())
    }
}

/// Where the slots stand on the bench, from left to right, in centimetres or pixels.
struct Bench {
    middles: BTreeMap<String, f32>,
    sizes: BTreeMap<String, Vec3>,
    right: f32,
}

impl Bench {
    fn of(book: &Book) -> Result<Self, String> {
        let mut sizes = BTreeMap::new();
        for (key, face) in &book.parts {
            let form = Form::new(face, false).map_err(|e| format!("{key} {e}"))?;
            sizes.insert(key.clone(), (form.max - form.min).max(Vec3::ONE));
        }
        let gap = sizes.values().map(|s| s.x).fold(0., f32::max) * 0.25;
        let total = sizes.values().map(|s| s.x + gap).sum::<f32>() - gap;
        let mut at = -total * 0.5;
        let mut middles = BTreeMap::new();
        for (key, size) in &sizes {
            middles.insert(key.clone(), at + size.x * 0.5);
            at += size.x + gap;
        }
        Ok(Self {
            middles,
            sizes,
            right: total * 0.5,
        })
    }

    /// Far enough back to see all of it.
    fn frame(&self) -> f32 {
        let tall = self.sizes.values().map(|s| s.max_element());
        tall.fold(1., f32::max).max(self.right * 1.2)
    }
}

impl Book {
    /// Adds a round part of this size. Its key stays its own, in every copy of the project.
    pub fn add_slot(&mut self, slot: SheetSlot, mm: [u16; 3]) -> Result<String, String> {
        slot.validate()?;
        let sheet = (self.sheet.as_mut())
            .ok_or("No part sheet here: start a single part in Projects, then add to it")?;
        if sheet.len() >= 32 {
            return Err("Too many parts: use at most 32 in one look".into());
        }
        let n = 1 + sheet
            .keys()
            .filter_map(|k| k.strip_prefix("part/")?.split('-').next()?.parse().ok())
            .max()
            .unwrap_or(0_u32);
        // Two copies edited apart both reach the same number. The tail keeps them different.
        let tail = uuid::Uuid::new_v4().simple().to_string();
        let key = format!("part/{n}-{}", &tail[..8]);
        let flat = self.profile == Profile::Planar;
        let radius = f32::from(mm[0]) * if flat { 0.5 } else { 0.05 };
        let mut face = template::round(self.profile, radius);
        if !flat {
            face.resize(mm).map_err(|e| format!("{} {e}", slot.name))?;
            face.right = slot.function != Function::Body;
        }
        sheet.insert(key.clone(), slot);
        self.parts.insert(key.clone(), face);
        Ok(key)
    }

    /// A project that wears the removed slot falls back to its plain solid.
    pub fn remove_slot(&mut self, key: &str) -> Result<(), String> {
        let sheet = self.sheet.as_mut().ok_or("No part sheet here")?;
        if sheet.len() < 2 || sheet.remove(key).is_none() {
            return Err("Cannot remove this part: keep at least one in the look".into());
        }
        self.parts.remove(key);
        Ok(())
    }

    pub(super) fn check_sheet(&self, rig: &Rig) -> Result<(), String> {
        let Some(sheet) = &self.sheet else {
            return Ok(());
        };
        if !sheet.keys().eq(self.parts.keys())
            || self.parts.values().any(|s| s.mate.is_some())
            || !(self.seams.is_empty() && self.obstacles.is_empty() && self.contacts.is_empty())
        {
            return Err("Mixed part sheet: give every part one surface without a mirror, obstacles or joints".into());
        }
        let mut names = BTreeSet::new();
        for (key, slot) in sheet {
            slot.validate()?;
            if !names.insert(slot.name.to_lowercase()) {
                return Err(format!("Two parts are called {}: rename one", slot.name));
            }
            if rig.roles.get(key).map(|r| r.function) != Some(slot.function) {
                return Err(format!(
                    "{} changed its function: add a new part for the other use",
                    slot.name
                ));
            }
        }
        Ok(())
    }

    /// Puts the slots side by side. A saved project keeps what its author moved or added.
    pub fn lay_out(
        &self,
        title: &str,
        saved: Option<(Project, Rig, &Book)>,
    ) -> Result<(Project, Rig), String> {
        let sheet = self.sheet.as_ref().ok_or("No part sheet here")?;
        let flat = self.profile == Profile::Planar;
        let unit = if flat { 1. } else { 0.01 };
        let bench = Bench::of(self)?;
        let back = |bench: &Bench| {
            if flat {
                0.
            } else {
                (0.023 * bench.frame()).max(0.16)
            }
        };
        let fresh = saved.is_none();
        let (mut game, mut rig, reframe) = if let Some((game, rig, before)) = saved {
            // Follow with the camera only where the bench itself had put it.
            let old = [0., 0., back(&Bench::of(before)?)];
            let still = game.world.camera.position == old;
            (game, rig, still && before.parts != self.parts)
        } else {
            let mode = if flat { Mode::TwoD } else { Mode::ThreeD };
            let mut game = Project::starter(title, mode);
            game.physics.stamp();
            game.actors.clear();
            let rig = Rig {
                family: self.family.clone(),
                profile: self.profile,
                motion: "template.v1".into(),
                behavior: "inert.v1".into(),
                roles: Default::default(),
            };
            (game, rig, true)
        };
        let gone = |key: &String| !sheet.contains_key(key);
        for role in rig.roles.iter().filter(|(k, _)| gone(k)).map(|(_, r)| r) {
            game.remove_actor(&role.actor);
        }
        rig.roles.retain(|key, _| sheet.contains_key(key));
        let mut edge = (rig.roles.iter())
            .filter_map(|(key, role)| {
                Some(
                    game.actor(&role.actor)?.placement().position[0] / unit
                        + bench.sizes[key].x * 0.5,
                )
            })
            .fold(None, |edge, x| Some(x.max(edge.unwrap_or(x))))
            .unwrap_or(0.);
        let library = game.physics.materials.clone();
        for (key, slot) in sheet {
            if let Some(role) = rig.roles.get(key) {
                let actor = (game.actor_mut(&role.actor))
                    .ok_or_else(|| format!("Missing {}: restore its actor", slot.name))?;
                actor.name = slot.name.clone();
                continue;
            }
            let size = bench.sizes[key];
            let color = "#426658".to_owned();
            let radius = size.max_element() * 0.5 * unit;
            let mut actor = Actor::new(
                &slot.name,
                if flat {
                    Visual::Circle { color, radius }
                } else {
                    Visual::Sphere { color, radius }
                },
            );
            let x = if fresh {
                bench.middles[key]
            } else {
                let x = edge + size.x * 0.75;
                edge = x + size.x * 0.5;
                x
            };
            let mut place = actor.placement();
            place.position[0] = x * unit;
            actor.components.set_placement(place);
            rig.bind(key, slot.function, None, actor.id.clone())?;
            let id = game.add_actor(actor);
            game.active_scene_mut()
                .add_collider(&id, ColliderSpec::from_look(), &library)?;
        }
        if fresh {
            game.world.lighting.illuminance = 4800.;
            game.world.lighting.ambient_brightness = 530.;
            game.world.post.exposure_ev = 9.3;
            game.world.camera.look_at = [0.; 3];
        }
        if reframe {
            game.world.camera.position = [0., 0., back(&bench)];
            if flat {
                game.world.camera.zoom = (390. / bench.frame()).clamp(0.5, 8.);
            }
        }
        self.validate(&rig)?;
        Ok((game, rig))
    }

    /// A book of one part that was made without a sheet.
    pub fn standalone(&self, title: &str, function: Function) -> Result<(Project, Rig), String> {
        if self.parts.len() != 1 {
            return Err("Expected one part: name each slot of a part sheet instead".into());
        }
        let mut book = self.clone();
        let name = book.parts.keys().next().unwrap().clone();
        let slot = SheetSlot {
            name: name.clone(),
            function,
        };
        book.sheet = Some([(name, slot)].into());
        book.lay_out(title, None)
    }
}
