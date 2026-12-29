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
    /// Saved only with schema 2 so removing the last portal restores the original schema.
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

    pub(crate) fn for_document(&self, portals: bool) -> std::borrow::Cow<'_, Self> {
        if !portals || self.schema_version > SCHEMA_VERSION {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut saved = self.clone();
        saved.portal_base_schema = Some(self.schema_version);
        saved.schema_version = CONTINUOUS_PORTAL_SCHEMA;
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
            (0..=SCHEMA_VERSION, None) | (CONTINUOUS_PORTAL_SCHEMA, Some(0..=SCHEMA_VERSION)) => {
                Ok(())
            }
            _ => Err(format!(
                "This project uses unsupported physics schema {}: update Blockloom to open it",
                self.schema_version
            )),
        }
    }
}
