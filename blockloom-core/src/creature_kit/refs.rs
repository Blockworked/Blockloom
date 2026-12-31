//! References to an authored slot survive a rebuild. Actor IDs belong to one realization.
mod ranges;
use super::{
    Function, Rig,
    family::{self, Family, Part, Role},
    surface::{self, Book, Surface},
};
use crate::project::Project;
pub use ranges::{Range, Unit};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartRef {
    pub family: String,
    pub path: String,
    pub function: Function,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trait {
    Width,
    Height,
    Travel,
    Offset,
    Ink,
    Pattern,
    Shape,
    Grain,
    Material,
    SpanPercent,
    HeightPercent,
    TextureScale,
    Stencil,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraitRef {
    pub part: PartRef,
    pub field: Trait,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundPart {
    pub actor: String,
    pub socket: Option<String>,
    pub markings: BTreeSet<String>,
}

fn missing(path: &str) -> String {
    format!("Wrong or missing slot {path}: bind the same family, role path and function")
}

impl Rig {
    pub fn reference(&self, path: &str) -> Result<PartRef, String> {
        let role = self.roles.get(path).ok_or_else(|| missing(path))?;
        Ok(PartRef {
            family: self.family.clone(),
            path: path.into(),
            function: role.function,
        })
    }
}

impl PartRef {
    pub fn field(&self, field: Trait) -> TraitRef {
        TraitRef {
            part: self.clone(),
            field,
        }
    }

    pub fn resolve(&self, rig: &Rig) -> Result<BoundPart, String> {
        if &rig.reference(&self.path)? != self {
            return Err(missing(&self.path));
        }
        let role = &rig.roles[&self.path];
        let mut markings = BTreeSet::new();
        for child in rig
            .roles
            .values()
            .filter(|r| r.function == Function::Mark && r.socket.as_ref() == Some(&self.path))
        {
            if child.actor == role.actor || !markings.insert(child.actor.clone()) {
                return Err(missing(&self.path));
            }
        }
        Ok(BoundPart {
            actor: role.actor.clone(),
            socket: role.socket.clone(),
            markings,
        })
    }

    pub fn part<'a>(&self, family: &'a Family) -> Result<&'a Part, String> {
        let id = self
            .path
            .strip_prefix("part/")
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| missing(&self.path))?;
        let p = family.part(id).ok_or_else(|| missing(&self.path))?;
        let function = match p.role {
            Role::Anchor => Function::Support,
            Role::Plate => Function::Body,
            Role::Eye => Function::Eye,
            Role::Grip => Function::Contact,
        };
        if self.family != family.key
            || self.path != format!("part/{id}")
            || self.function != function
        {
            return Err(missing(&self.path));
        }
        Ok(p)
    }

    /// A reflected side owns its logical path but shares the primary surface.
    pub fn surface<'a>(&self, rig: &Rig, book: &'a Book) -> Result<(&'a str, &'a Surface), String> {
        self.resolve(rig)?;
        book.validate(rig)?;
        book.parts
            .iter()
            .find(|(path, face)| **path == self.path || face.mate.as_ref() == Some(&self.path))
            .map(|(path, face)| (path.as_str(), face))
            .ok_or_else(|| missing(&self.path))
    }

    /// Prepare a project copy with one terminal contact fitted or parked.
    /// The caller owns the decision, revision check and activation at a safe boundary.
    pub fn fit_contact(
        &self,
        family: &Family,
        rig: &Rig,
        source: &Project,
        fitted: bool,
    ) -> Result<Project, String> {
        self.set_contact(family, rig, source, fitted, |p| {
            family::review_project(family, p, rig)
        })
    }

    /// Use an accepted surface as-is. No generation runs during a refit.
    pub fn fit_painted_contact(
        &self,
        family: &Family,
        rig: &Rig,
        source: &Project,
        assets: &std::path::Path,
        fitted: bool,
    ) -> Result<Project, String> {
        let book = surface::load(assets)?;
        self.set_contact(family, rig, source, fitted, |p| {
            surface::verify(assets, p, rig, &book)?;
            book.review_family(family, p, rig)
        })
    }

    fn set_contact(
        &self,
        family: &Family,
        rig: &Rig,
        source: &Project,
        fitted: bool,
        check: impl FnOnce(&Project) -> Result<(), String>,
    ) -> Result<Project, String> {
        if self.part(family)?.role != Role::Grip {
            return Err("Expected a terminal contact: select the sliding grip".into());
        }
        let target = self.resolve(rig)?;
        let mut project = source.clone();
        let actors = std::iter::once(&target.actor).chain(&target.markings);
        let set = |p: &mut Project, enabled: bool| -> Result<(), String> {
            for id in actors.clone() {
                let a = p.actor_mut(id).ok_or_else(|| missing(&self.path))?;
                let collider = a
                    .components
                    .colliders()
                    .next()
                    .ok_or_else(|| missing(&self.path))?
                    .id
                    .clone();
                let solid = a
                    .components
                    .collider_mut(&collider)
                    .ok_or_else(|| missing(&self.path))?;
                solid.enabled = enabled;
                a.components.set_visible(enabled);
            }
            Ok(())
        };
        // Validate the complete realization before disabling a contact and all its inlays.
        set(&mut project, true)?;
        check(&project)?;
        if !fitted {
            set(&mut project, false)?
        }
        Ok(project)
    }
}
