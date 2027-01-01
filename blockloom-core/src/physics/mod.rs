//! The physics document: Rigidbody, Collider and the ownership that joins them.
//!
//! Phase 1 of `docs/physics-and-character-controller-plan.md`. This module is the
//! saved model and its rules and nothing else: specs ([`spec`]), reusable surfaces
//! ([`material`]), property metadata ([`meta`]), validation ([`validate`]), who
//! owns which shape ([`ownership`]), editing transactions ([`edit`]) and the
//! conversion of legacy `Body` components ([`migrate`]).
//!
//! The runtime does not read any of it yet (Phase 2 does): an actor's physics
//! still comes from its `Body` until a project is deliberately migrated, so opening,
//! playing and saving an existing project is unchanged. Run state (velocity,
//! contacts, sleeping) never appears here.

use blockloom_schema_derive::Schema;
pub mod cloth;
pub mod contacts;
pub mod controller;
pub mod cook;
pub mod doorway;
pub mod doorway3;
pub mod edit;
pub mod genres;
pub mod geometry;
pub mod ids;
pub mod joints;
pub mod layers;
pub mod material;
pub mod meta;
pub mod migrate;
pub mod motor;
pub mod ops;
pub mod ownership;
pub mod plan;
pub mod presets;
pub mod query;
pub mod sample;
pub mod spec;
pub mod validate;
pub mod vr_starter;

pub use contacts::{
    ContactEvent, ContactKind, ContactPayload, ContactPhase, ContactPoint, ContactScope,
    ContactTracker, Endpoint, ExitReason, PairHandle,
};
pub use cook::{CollisionLookup, CookSettings, Cooked, MeshKind};
pub use ids::{ColliderId, ComponentId, ConstraintId};
pub use joints::{
    AxisMode, ConstraintKind, ConstraintPlan, ConstraintSpec, JointCommand, JointStatus, JointVerb,
    Limit, Motor, MotorMode, SpringSpec,
};
pub use layers::{ColliderFilter, LayerSettings, layer_bit, needs_exact, pair_collides};
pub use material::{
    CombineMode, MaterialBody, MaterialDef, MaterialLibrary, MaterialOverrides, MaterialRef,
    PhysicsMaterial, PhysicsMaterial2D,
};
pub use migrate::{ActorMigration, shape_from_look};
pub use ops::{ForceMode, world_inertia};
pub use ownership::{BodyEntry, ColliderOwnership, LocalPose, PhysicsOwnership};
pub use plan::{
    BodyPlan, ColliderPlan, ControllerPlan, ExtraMass, MotorInstall, PhysicsPlan, PlannedMaterial,
    PlannedShape,
};
pub use spec::{
    Axis, BodyType, ColliderGeometry, ColliderShape, ColliderSpec, CollisionDetection, Constraints,
    Interpolation, LayerOverrides, MassSource, RigidbodySpec,
};
pub use validate::{PhysicsIssue, Severity, validate_scene};

use serde::{Deserialize, Serialize};

/// Ordinary physics edits stamp schema 1. Untouched projects still read as 0.
pub const SCHEMA_VERSION: u32 = 1;
const CONTINUOUS_PORTAL_SCHEMA: u32 = 2;
const CLOTH_SCHEMA: u32 = 3;
const MATERIAL_SCHEMA: u32 = 4;
const PLANET_SCHEMA: u32 = 5;

/// The strongest reader requirement among the actors written to disk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u32)]
pub(crate) enum DocumentGuard {
    #[default]
    Ordinary,
    ContinuousPortals = CONTINUOUS_PORTAL_SCHEMA,
    Cloth = CLOTH_SCHEMA,
    Materials = MATERIAL_SCHEMA,
    /// An older editor would drop the planets and keep the rest.
    Planets = PLANET_SCHEMA,
}

impl DocumentGuard {
    pub(crate) fn saved(project: &crate::project::Project) -> Self {
        if !project.planets.is_empty()
            || project.celestial.is_some()
            || crate::planet::used(project)
        {
            Self::Planets
        } else if project.living.materials.is_some() {
            Self::Materials
        } else {
            Self::project(project)
        }
    }

    pub(crate) fn actor(actor: &crate::project::Actor) -> Self {
        if actor.components.deformable_surface().is_some() {
            Self::Cloth
        } else if actor
            .components
            .room()
            .is_some_and(|r| r.doorway_3d.continuous.is_some())
        {
            Self::ContinuousPortals
        } else {
            Self::Ordinary
        }
    }

    /// What a scene's own file needs, planets too.
    pub(crate) fn scene(actors: &[crate::project::Actor]) -> Self {
        match crate::planet::of_actors(actors).next() {
            Some(_) => Self::Planets,
            None => Self::actors(actors),
        }
    }

    pub(crate) fn actors(actors: &[crate::project::Actor]) -> Self {
        actors.iter().map(Self::actor).max().unwrap_or_default()
    }

    pub(crate) fn project(project: &crate::project::Project) -> Self {
        project
            .scenes
            .iter()
            .map(|s| Self::actors(&s.actors))
            .max()
            .unwrap_or_default()
    }
}

/// Which collision behavior a project asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Schema)]
pub enum CompatibilityProfile {
    /// The behavior projects had before this system: the runtime keeps the old
    /// trigger and static-touch quirks.
    #[default]
    Legacy,
    /// The documented Unity-style matrix. New projects use it once the runtime
    /// reads these components.
    Unity,
}

/// Project-wide physics settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default, Schema)]
pub struct PhysicsSettings {
    /// 0 for a project that has none of this yet.
    #[serde(default)]
    pub schema_version: u32,
    /// Keep the schema 2 spelling so removing the last guarded component restores the base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(skip)]
    pub portal_base_schema: Option<u32>,
    #[serde(default)]
    pub profile: CompatibilityProfile,
    #[serde(default)]
    pub materials: MaterialLibrary,
    #[serde(default)]
    pub layers: LayerSettings,
    /// How collision meshes are cooked.
    #[serde(default, skip_serializing_if = "CookSettings::is_default")]
    pub cooking: CookSettings,
}

impl PhysicsSettings {
    /// True when nothing here differs from a project that never heard of it, so
    /// the project file is written without the section.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Marks the project as using the current schema.
    pub fn stamp(&mut self) {
        self.schema_version = SCHEMA_VERSION;
    }

    pub(crate) fn for_document(&self, guard: DocumentGuard) -> std::borrow::Cow<'_, Self> {
        if guard == DocumentGuard::Ordinary || self.schema_version > SCHEMA_VERSION {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut saved = self.clone();
        saved.portal_base_schema = Some(self.schema_version);
        saved.schema_version = guard as u32;
        std::borrow::Cow::Owned(saved)
    }

    pub(crate) fn into_project(mut self) -> Result<Self, String> {
        self.check_version()?;
        if let Some(base) = self.portal_base_schema.take() {
            self.schema_version = base;
        }
        Ok(self)
    }

    /// An error for a document written by a newer Blockloom.
    pub fn check_version(&self) -> Result<(), String> {
        match (self.schema_version, self.portal_base_schema) {
            (0..=SCHEMA_VERSION, None)
            | (
                CONTINUOUS_PORTAL_SCHEMA | CLOTH_SCHEMA | MATERIAL_SCHEMA | PLANET_SCHEMA,
                Some(0..=SCHEMA_VERSION),
            ) => Ok(()),
            _ => Err(format!(
                "This project uses unsupported physics schema {}: update Blockloom to open it",
                self.schema_version
            )),
        }
    }
}
