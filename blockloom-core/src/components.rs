//! An actor's properties, as components.
//!
//! Everything an actor *is* - where it stands, what it looks like, whether
//! physics owns it, whether it is drawn - is one entry in its
//! [`Components`] list rather than a fixed field, and the runtime turns each
//! entry into the Bevy component it names. Removing `Body` really does leave
//! the actor without a rigid body; removing `Look` leaves a positioned,
//! scriptable actor with nothing to draw.
//!
//! Four components have no fixed-field ancestor. [`ActorComponent::Camera`]
//! attaches the world camera to the actor, in first person, third person or
//! plain follow. [`ActorComponent::Script`] names a Rust file in the project's
//! `assets/scripts`, compiled and loaded by the runtime (see
//! [`crate::script`]). [`ActorComponent::Custom`] is a named bag of values the
//! project invents - `Health { hp, armour }` - which blocks, scripts and the
//! inspector all read and write by name.

use crate::ai::BrainSpec;
use crate::animation::AnimationSpec;
use crate::light2d::Light2dSpec;
use crate::material::{ParticleSpec, SurfaceMaterial, TrailSpec};
use crate::physics::cloth::DeformableSurface;
use crate::physics::controller::CharacterControllerSpec;
use crate::physics::motor::CharacterMotorSpec;
use crate::physics::{ColliderId, ColliderSpec, ConstraintId, ConstraintSpec, RigidbodySpec};
use crate::player_camera::PlayerCameraSpec;
use crate::probe::ProbeSpec;
use crate::scene::{Physics, Placement, Visual};
use crate::sprite2d::SpriteSpec;
use crate::terrain::TerrainSpec;
use crate::tilemap::{ParallaxSpec, RoomSpec};
use crate::value::Evaluated;
use crate::volume::VolumeSpec;
use crate::water::{BuoyancySpec, WaterSpec};
use blockloom_plugin_api::record::PluginRecord;
use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};

/// The components every project knows about by name. A custom component
/// can't take one of these names.
pub const BUILT_IN_NAMES: &[&str] = &[
    "Place",
    "Look",
    "Render",
    "Body",
    "Rigidbody",
    "DeformableSurface",
    "Collider",
    "Constraint",
    "CharacterController",
    "CharacterMotor",
    "PlayerCamera",
    "Joint",
    "Brain",
    "JobSpot",
    "Passage",
    "Pathfinder",
    "Crossing",
    "MovingDeck",
    "DeckStop",
    "Camera",
    "Script",
    "Parent",
    "Material",
    "Emitter",
    "Trail",
    "Light",
    "Light2D",
    "Conveyor",
    "Hazard",
    "Animation",
    "Volume",
    "Probe",
    "Terrain",
    "Corridor",
    "Worldgen",
    "Captured",
    "Machine",
    "Needle",
    "SpaceMover",
    "SpaceProp",
    "Sprite",
    "Fracture",
    "Water",
    "Buoyancy",
    "Grabbable",
    "VrPlayer",
    "VrSticks",
    "VrWorn",
    "Parallax",
    "Room",
    "Persist",
    "SoundZone",
    "EncounterZone",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Schema)]
pub enum JointKind {
    #[default]
    Fixed,
    Hinge,
    Rope,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct JointSpec {
    /// Actor id at the other end of the joint.
    pub target: String,
    #[serde(default)]
    pub kind: JointKind,
    /// Anchor in this actor's local frame.
    #[serde(default)]
    pub anchor: [f32; 3],
    /// Maximum rope length; ignored by fixed and hinge joints.
    #[serde(default = "default_rope_length")]
    pub length: f32,
}

fn default_rope_length() -> f32 {
    2.0
}

impl Default for JointSpec {
    fn default() -> Self {
        Self {
            target: String::new(),
            kind: JointKind::Fixed,
            anchor: [0.0; 3],
            length: default_rope_length(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Schema)]
pub enum LightKind {
    /// Shines every way from the actor.
    #[default]
    Point,
    /// A cone down the actor's forward (-Z) axis.
    Spot,
    /// A glowing rectangle facing the actor's forward (-Z) axis, `width` by
    /// `height`. Soft, LTC-shaded speculars; casts no shadow maps.
    Rect,
    /// A glowing disc facing forward, `width` across. Drawn as the square of
    /// the same area, which is what Bevy's area lights offer.
    Disk,
}

/// What a light's `intensity` is measured in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, Schema)]
pub enum LightUnit {
    /// Luminous power, all directions together.
    #[default]
    Lumens,
    /// Luminous intensity down the brightest direction - what an IES file
    /// and a fixture's datasheet quote.
    Candela,
}

/// A light in physical units. 3D only: a 2D world has no lights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct LightSpec {
    #[serde(default)]
    #[schema(label = "Kind")]
    pub kind: LightKind,
    #[serde(default = "default_light_color")]
    pub color: String,
    /// Luminous power in lumens. A household bulb is about 800. A spot's
    /// power isn't gathered into its cone, so a narrow one is no brighter.
    #[serde(default = "default_lumens")]
    #[schema(min = 0)]
    pub intensity: f32,
    /// Metres past which the light no longer reaches.
    #[serde(default = "default_light_range")]
    #[schema(unit = "m", min = 0.01)]
    pub range: f32,
    /// Metres. A bigger emitter softens highlights and shadow edges.
    #[serde(default)]
    #[schema(unit = "m", min = 0, show_if = "kind in [Point, Spot]")]
    pub radius: f32,
    /// Degrees from the spot's axis where the falloff starts.
    #[serde(default = "default_inner_angle")]
    #[schema(
        label = "Cone inner",
        unit = "°",
        min = 0,
        max = 179,
        show_if = "kind = Spot"
    )]
    pub inner_angle: f32,
    /// Degrees from the spot's axis where the light ends.
    #[serde(default = "default_outer_angle")]
    #[schema(
        label = "Cone outer",
        unit = "°",
        min = 0,
        max = 179,
        show_if = "kind = Spot"
    )]
    pub outer_angle: f32,
    /// Whether the light casts shadow maps. An area light casts a point
    /// light's, from its centre.
    #[serde(default)]
    #[schema(show_if = "kind in [Point, Spot]")]
    pub shadows: bool,
    #[serde(default)]
    #[schema(label = "Unit")]
    pub unit: LightUnit,
    /// Metres across a rect light (or a disk's diameter), and a rect's height.
    #[serde(default = "default_area_side")]
    #[schema(
        label = "Size",
        unit = "m",
        min = 0.01,
        show_if = "kind in [Rect, Disk]"
    )]
    pub width: f32,
    #[serde(default = "default_area_side")]
    #[schema(unit = "m", min = 0.01, show_if = "kind = Rect")]
    pub height: f32,
    /// An image asset projected through the light like a gobo; only its red
    /// channel counts. A point light repeats it on each of its six sides.
    /// Empty for none.
    #[serde(default)]
    #[schema(asset = "image", show_if = "kind = Spot")]
    pub cookie: String,
    /// How many times the cookie repeats across the beam.
    #[serde(default = "default_cookie_tiling")]
    #[schema(label = "Tiling", min = 0.01, show_if = "kind = Spot && cookie")]
    pub cookie_tiling: f32,
    /// An `.ies` profile shaping a spot's beam. With [`LightUnit::Candela`],
    /// `intensity` is the profile's peak.
    #[serde(default)]
    #[schema(
        label = "IES profile",
        asset = "light",
        show_if = "kind in [Point, Spot]"
    )]
    pub ies: String,
    /// Screen-space shadows under feet and small clutter, which shadow maps
    /// are too coarse to catch. Needs the project's contact shadows on.
    #[serde(default)]
    #[schema(label = "Contact", show_if = "kind in [Point, Spot]")]
    pub contact_shadows: bool,
    /// Shadows that soften with distance from their caster (PCSS). Needs the
    /// light's `radius` above zero to have a size to soften by.
    #[serde(default)]
    #[schema(label = "Soft (PCSS)", show_if = "kind in [Point, Spot] && shadows")]
    pub soft_shadows: bool,
    /// Overrides Bevy's own shadow biases when set.
    #[serde(default)]
    #[schema(
        label = "Depth bias",
        min = 0,
        show_if = "kind in [Point, Spot] && shadows"
    )]
    pub shadow_depth_bias: Option<f32>,
    #[serde(default)]
    #[schema(
        label = "Normal bias",
        min = 0,
        show_if = "kind in [Point, Spot] && shadows"
    )]
    pub shadow_normal_bias: Option<f32>,
    /// Whether ray-traced lighting traces this light. Off leaves it out of
    /// the traced world, lighting only what the raster rig still draws.
    #[serde(default = "default_true")]
    #[schema(label = "Traced")]
    pub ray_traced: bool,
    /// Whether it lights volumetric fog.
    #[serde(default = "default_true")]
    #[schema(label = "Lights fog")]
    pub volumetric: bool,
    /// A visible beam of its own, and the dust drifting in it.
    #[serde(default)]
    #[schema(show_if = "kind in [Point, Spot]")]
    pub beam: crate::fog::Beam,
}

fn default_true() -> bool {
    true
}

fn default_area_side() -> f32 {
    1.0
}

fn default_cookie_tiling() -> f32 {
    1.0
}

fn default_light_color() -> String {
    "#FFFFFF".to_string()
}

fn default_lumens() -> f32 {
    800.0
}

fn default_light_range() -> f32 {
    20.0
}

fn default_inner_angle() -> f32 {
    30.0
}

fn default_outer_angle() -> f32 {
    45.0
}

impl Default for LightSpec {
    fn default() -> Self {
        Self {
            kind: LightKind::Point,
            color: default_light_color(),
            intensity: default_lumens(),
            range: default_light_range(),
            radius: 0.0,
            inner_angle: default_inner_angle(),
            outer_angle: default_outer_angle(),
            shadows: false,
            unit: LightUnit::Lumens,
            width: default_area_side(),
            height: default_area_side(),
            cookie: String::new(),
            cookie_tiling: default_cookie_tiling(),
            ies: String::new(),
            contact_shadows: false,
            soft_shadows: false,
            shadow_depth_bias: None,
            shadow_normal_bias: None,
            ray_traced: true,
            volumetric: true,
            beam: crate::fog::Beam::default(),
        }
    }
}

impl LightSpec {
    /// The spot cone in radians, inner never past outer and outer short of
    /// a half turn, which is as wide as a cone gets.
    pub fn cone(&self) -> (f32, f32) {
        let outer = self.outer_angle.clamp(0.1, 89.9).to_radians();
        let inner = self.inner_angle.clamp(0.0, 89.9).to_radians().min(outer);
        (inner, outer)
    }

    /// The intensity as lumens, which is what every Bevy light takes. A
    /// candela figure spreads over the whole sphere, the way Bevy's point
    /// and spot lights do; `peak` is the brightest direction's share of it
    /// (an IES profile's max over its own normalised table is 1).
    pub fn lumens(&self) -> f32 {
        let intensity = self.intensity.max(0.0);
        match self.unit {
            LightUnit::Lumens => intensity,
            LightUnit::Candela => intensity * 4.0 * std::f32::consts::PI,
        }
    }

    /// A rect's sides in metres, or for a disk the side of the square of
    /// its area (which the renderer turns back into the disk).
    pub fn area_size(&self) -> (f32, f32) {
        let width = self.width.max(0.01);
        match self.kind {
            LightKind::Disk => {
                let side = width * std::f32::consts::PI.sqrt() / 2.0;
                (side, side)
            }
            _ => (width, self.height.max(0.01)),
        }
    }

    pub fn is_area(&self) -> bool {
        matches!(self.kind, LightKind::Rect | LightKind::Disk)
    }
}

/// One component on an actor. Serialized internally-tagged, so a component
/// reads as `{"component": "Body", "physics": {...}}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
#[serde(tag = "component")]
#[allow(clippy::large_enum_variant)]
pub enum ActorComponent {
    /// Where the actor stands - its Bevy `Transform`. Every actor has one:
    /// there is nowhere for an entity without a transform to be drawn.
    Place { placement: Placement },
    /// What the actor looks like, and so what shape it collides with.
    Look { visual: Visual },
    /// Whether the actor is drawn, and how it sorts. Absent means visible
    /// on layer 0. In 2D a higher layer draws on top: the final depth is
    /// the placement's z plus the layer.
    Render {
        visible: bool,
        #[serde(default)]
        layer: i32,
    },
    /// A rigid body and collider. Absent means blocks move the actor and
    /// nothing else does.
    Body { physics: Physics },
    /// Motion, mass and integration, independent of any shape (see
    /// [`crate::physics`]). At most one per actor.
    Rigidbody { rigidbody: RigidbodySpec },
    /// Owns the simulated cloth surface. Keep Look for removal and undo.
    DeformableSurface { surface: DeformableSurface },
    /// One collision shape. Repeatable: an actor may carry several, each addressed
    /// by its [`ColliderId`], never by name.
    Collider { collider: ColliderSpec },
    /// A joint to another body or the world. Repeatable: addressed by its
    /// [`ConstraintId`], never by name.
    Constraint { constraint: ConstraintSpec },
    /// A capsule moved by blocks or scripts against the world (see
    /// [`crate::physics::controller`]). At most one per actor.
    CharacterController { controller: CharacterControllerSpec },
    /// The reusable movement layer over a CharacterController (see
    /// [`crate::physics::motor`]). Needs the controller; at most one per actor.
    CharacterMotor { motor: CharacterMotorSpec },
    /// Look input, wall avoidance and dead zones for the actor's Camera (see
    /// [`crate::player_camera`]). Configures that camera; never adds one.
    PlayerCamera { player_camera: PlayerCameraSpec },
    /// Constrains this body to another actor. A chain of hinged bodies makes
    /// a ragdoll while the usual parent hierarchy remains independent.
    Joint { joint: JointSpec },
    /// A behavior tree with a target, sight cone and crowd spacing.
    Brain { brain: BrainSpec },
    /// Somewhere one character at a time can work, sit or stand guard.
    JobSpot {
        job_spot: crate::ai::jobs::JobSpotSpec,
    },
    /// A doorway or gap that characters walk through one at a time.
    Passage {
        passage: crate::ai::passage::PassageSpec,
    },
    /// Walks routes its own body fits, over floors that may change or move.
    Pathfinder {
        pathfinder: crate::nav::agent::PathfinderSpec,
    },
    /// A way to another actor that isn't walked, such as a jump or a ladder.
    Crossing {
        crossing: crate::nav::agent::CrossingSpec,
    },
    /// A floor that carries characters between its stops.
    MovingDeck {
        moving_deck: crate::nav::agent::MovingDeckSpec,
    },
    /// Where characters get on and off a moving deck.
    DeckStop {
        deck_stop: crate::nav::agent::DeckStopSpec,
    },
    /// Puts the world camera on this actor.
    Camera { camera: CameraAttach },
    /// A Rust file under the project's `assets/scripts`, compiled to a shared
    /// library the runtime loads and ticks. `path` is relative to the project
    /// folder - see [`crate::script`].
    Script { path: String },
    /// Hangs this actor off another one: every move the parent makes is
    /// made to it too. `parent` is the other actor's id.
    ///
    /// `offset` is where the child stands in its parent's frame. `None` -
    /// which is what a document written before offsets says - means the
    /// child keeps the world position its `Place` gives it, both when the
    /// world is built and when `set my parent to` hangs it off someone new.
    Parent {
        parent: String,
        #[serde(default)]
        offset: Option<[f32; 3]>,
    },
    /// A named set of values this project invented, readable and writable
    /// from blocks.
    Custom {
        name: String,
        #[serde(default)]
        fields: Vec<ComponentField>,
    },
    /// What the surface is made of: PBR properties and optional custom
    /// shader effect. Absent means flat color or plain image.
    Material {
        material: SurfaceMaterial,
        /// The `.blockmaterial` this one follows, when it is an instance.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schema(skip)]
        source: Option<crate::linked::AssetLink>,
    },
    Fracture {
        fracture: crate::destruction::FractureSpec,
    },
    /// A particle emitter: sparks, smoke, splash. Runs while attached, so
    /// `detach` doubles as the stop button for a burst.
    Emitter { emitter: ParticleSpec },
    /// A motion trail: fading snapshots of where the actor just was.
    Trail { trail: TrailSpec },
    /// A point or spot light riding the actor.
    Light { light: LightSpec },
    /// A 2D point or spot light, lighting the layers under the world's
    /// `lighting2d` multiply layer. 2D only.
    Light2d { light2d: Light2dSpec },
    /// A conveyor belt: carries the motors standing on it. 2D only.
    Conveyor {
        conveyor: crate::movers::ConveyorSpec,
    },
    /// A hurt volume: knocks back the motors that touch it. 2D only.
    Hazard { hazard: crate::movers::HazardSpec },
    /// A region that changes how the listener hears: reverb and muffle.
    SoundZone {
        zone: crate::soundscape::SoundZoneSpec,
    },
    /// A gameplay encounter region with instance-local typed action slots.
    EncounterZone {
        #[serde(default = "crate::encounter::default_encounter_bounds")]
        bounds: crate::encounter::EncounterBounds,
        zone: crate::encounter::EncounterZoneSpec,
        #[serde(default)]
        #[schema(skip)]
        zone_id: String,
    },
    /// Sprite flipbooks and the named states over them. The runtime's player
    /// swaps the displayed frame; `play clip` changes state and `when
    /// animation ends` fires the transition.
    Animation { animation: AnimationSpec },
    /// An environment volume: a region that lays its own look over the
    /// project's, blended by where the camera stands.
    Volume { volume: VolumeSpec },
    /// A light probe: a box whose reflections (a cubemap) or bounced light
    /// (an irradiance grid) are baked from where it stands.
    Probe { probe: ProbeSpec },
    /// Heightmap ground centred on the actor, with painted layers, grass
    /// and scattered trees and rocks. 3D only.
    Terrain { terrain: TerrainSpec },
    /// A road, rail line, river, path or pipe swept along knots, drawn and
    /// measured from one bake. A `Collider` shaped `Corridor` makes it solid.
    Corridor {
        corridor: Box<crate::corridor::Corridor>,
    },
    /// Grows a `.blockgen` graph into the scene: the actor's own Terrain, and
    /// the plants, buildings, water and ways on it.
    Worldgen {
        worldgen: Box<crate::worldgen::Worldgen>,
    },
    /// What was adopted here from a capture of a real place. An editor's own
    /// note, which no game carries. 3D only.
    Captured {
        captured: Box<crate::captured::Captured>,
    },
    /// Doors, lifts, switches and stores joined into one working thing, with
    /// rules about what may happen when. 3D only.
    Machine {
        machine: Box<crate::machine::MachineSpec>,
    },
    /// On a free pivot: it keeps its direction whoever carries it, so in a
    /// curved world the way taken shows in where it points. 3D only.
    Needle { needle: crate::curved::NeedleSpec },
    /// Flies or walks through a scene whose whole space curves, with a size
    /// and a camera. 3D only.
    SpaceMover {
        mover: crate::curved::free::MoverSpec,
    },
    /// Drifts, spins and bounces in a scene whose whole space curves, and can
    /// be carried. 3D only.
    SpaceProp { prop: crate::curved::free::PropSpec },
    /// 2D dials over the look: flips, 9-slice, stacking, palette swap,
    /// outline, and the order and Y-sort inside the Render layer.
    Sprite { sprite: SpriteSpec },
    /// An ocean, a lake or a river whose surface rests at the actor.
    Water { water: WaterSpec },
    /// Floats a body on whatever water it is in.
    Buoyancy { buoyancy: BuoyancySpec },
    /// Lets a VR hand pick it up, hold it and throw it. 3D only.
    Grabbable {
        grabbable: crate::grab::GrabbableSpec,
    },
    /// Plays this actor from a VR headset: how the player's room maps onto
    /// it. 3D only.
    VrPlayer {
        vr_player: crate::vr_player::VrPlayerSpec,
    },
    /// The usual sticks for a VR player: walk, turn, teleport. 3D only.
    VrSticks {
        vr_sticks: crate::vr_player::VrSticksSpec,
    },
    /// Wears this actor on one of the VR player's hands, in place of the
    /// plain controller. 3D only.
    VrWorn { vr_worn: crate::grab::VrWornSpec },
    /// Holds water and passes it to the moist bodies it touches: cloth
    /// wicks, soil soaks, a seed sprouts.
    Moisture {
        moisture: crate::material_flow::MoistureSpec,
    },
    /// A 2D layer that scrolls at its own rate against the camera.
    Parallax { parallax: ParallaxSpec },
    /// A 2D room: bounds the camera keeps inside, and `when actor enters
    /// room` fires across.
    Room { room: RoomSpec },
    /// Keeps this actor across scene switches: a `switch scene to` carries it,
    /// live position, variables and attached components included, into the
    /// new scene instead of unloading it with the old one. Opt-in per actor,
    /// the DontDestroyOnLoad half of multi-scene support.
    Persist,
    /// Placed from a `.blockprefab`: which one, and what this copy overrides.
    /// The editor rebuilds the actor when the prefab changes; the runtime
    /// ignores it.
    Prefab { prefab: crate::prefab::PrefabLink },
    /// A component a plugin owns. The document stores its payload as the
    /// plugin's schema describes it and never interprets it, so a project
    /// whose plugin is missing still opens, saves and round-trips it intact.
    Plugin { record: PluginRecord },
}

impl ActorComponent {
    /// What the editor and the blocks call this component.
    pub fn name(&self) -> &str {
        match self {
            ActorComponent::Place { .. } => "Place",
            ActorComponent::Look { .. } => "Look",
            ActorComponent::Render { .. } => "Render",
            ActorComponent::Body { .. } => "Body",
            ActorComponent::Rigidbody { .. } => "Rigidbody",
            ActorComponent::DeformableSurface { .. } => "DeformableSurface",
            ActorComponent::Collider { .. } => "Collider",
            ActorComponent::Constraint { .. } => "Constraint",
            ActorComponent::CharacterController { .. } => "CharacterController",
            ActorComponent::CharacterMotor { .. } => "CharacterMotor",
            ActorComponent::PlayerCamera { .. } => "PlayerCamera",
            ActorComponent::Joint { .. } => "Joint",
            ActorComponent::Brain { .. } => "Brain",
            ActorComponent::JobSpot { .. } => "JobSpot",
            ActorComponent::Passage { .. } => "Passage",
            ActorComponent::Pathfinder { .. } => "Pathfinder",
            ActorComponent::Crossing { .. } => "Crossing",
            ActorComponent::MovingDeck { .. } => "MovingDeck",
            ActorComponent::DeckStop { .. } => "DeckStop",
            ActorComponent::Camera { .. } => "Camera",
            ActorComponent::Script { .. } => "Script",
            ActorComponent::Parent { .. } => "Parent",
            ActorComponent::Material { .. } => "Material",
            ActorComponent::Emitter { .. } => "Emitter",
            ActorComponent::Trail { .. } => "Trail",
            ActorComponent::Light { .. } => "Light",
            ActorComponent::Light2d { .. } => "Light2D",
            ActorComponent::Conveyor { .. } => "Conveyor",
            ActorComponent::Hazard { .. } => "Hazard",
            ActorComponent::SoundZone { .. } => "SoundZone",
            ActorComponent::EncounterZone { .. } => "EncounterZone",
            ActorComponent::Animation { .. } => "Animation",
            ActorComponent::Volume { .. } => "Volume",
            ActorComponent::Probe { .. } => "Probe",
            ActorComponent::Terrain { .. } => "Terrain",
            ActorComponent::Corridor { .. } => "Corridor",
            ActorComponent::Worldgen { .. } => "Worldgen",
            ActorComponent::Captured { .. } => "Captured",
            ActorComponent::Machine { .. } => "Machine",
            ActorComponent::Needle { .. } => "Needle",
            ActorComponent::SpaceMover { .. } => "SpaceMover",
            ActorComponent::SpaceProp { .. } => "SpaceProp",
            ActorComponent::Sprite { .. } => "Sprite",
            ActorComponent::Fracture { .. } => "Fracture",
            ActorComponent::Water { .. } => "Water",
            ActorComponent::Buoyancy { .. } => "Buoyancy",
            ActorComponent::Grabbable { .. } => "Grabbable",
            ActorComponent::VrPlayer { .. } => "VrPlayer",
            ActorComponent::VrSticks { .. } => "VrSticks",
            ActorComponent::VrWorn { .. } => "VrWorn",
            ActorComponent::Moisture { .. } => "Moisture",
            ActorComponent::Parallax { .. } => "Parallax",
            ActorComponent::Room { .. } => "Room",
            ActorComponent::Persist => "Persist",
            ActorComponent::Prefab { .. } => "Prefab",
            ActorComponent::Plugin { record } => record.name(),
            ActorComponent::Custom { name, .. } => name,
        }
    }

    /// The id of a collider component, which is how a repeated one is addressed.
    pub fn constraint_id(&self) -> Option<&ConstraintId> {
        match self {
            ActorComponent::Constraint { constraint } => Some(&constraint.id),
            _ => None,
        }
    }

    pub fn collider_id(&self) -> Option<&ColliderId> {
        match self {
            ActorComponent::Collider { collider } => Some(&collider.id),
            _ => None,
        }
    }

    /// True for the one component an actor can't be without.
    pub fn is_required(&self) -> bool {
        matches!(self, ActorComponent::Place { .. })
    }
}

/// How the camera sits on the actor it is attached to. In a 2D project all
/// three views centre the camera on the actor: there is no depth to stand in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default, Schema)]
pub enum CameraView {
    /// Keeps the world camera's own offset, centred on the actor.
    #[default]
    Follow,
    /// Sits at the actor's eye: yaw from the actor, `pitch` from this rig.
    /// `set camera pitch` drives that angle mid-run.
    FirstPerson,
    /// Sits `distance` behind and `pitch` degrees above the actor, looking
    /// back at it.
    ThirdPerson,
}

/// The camera component's settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Schema)]
pub struct CameraAttach {
    #[serde(default)]
    pub view: CameraView,
    /// Offset from the actor's origin, in the actor's own frame: the eye in
    /// first person, the point the boom looks at in third.
    #[serde(default = "default_eye")]
    pub offset: [f32; 3],
    /// How far behind the actor a third-person camera sits.
    #[serde(default = "default_distance")]
    pub distance: f32,
    /// How far above the actor a third-person camera looks down from, in
    /// degrees; a first-person camera's look-up angle, also in degrees.
    #[serde(default = "default_pitch")]
    pub pitch: f32,
    /// Vertical field of view, in degrees. What a settings slider drives.
    #[serde(default = "default_fov")]
    pub fov: f32,
}

fn default_eye() -> [f32; 3] {
    [0.0, 0.6, 0.0]
}

fn default_distance() -> f32 {
    6.0
}

fn default_pitch() -> f32 {
    15.0
}

fn default_fov() -> f32 {
    75.0
}

impl Default for CameraAttach {
    fn default() -> Self {
        Self {
            view: CameraView::default(),
            offset: default_eye(),
            distance: default_distance(),
            pitch: default_pitch(),
            fov: default_fov(),
        }
    }
}

/// One value on a custom component.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Schema)]
pub struct ComponentField {
    pub name: String,
    pub value: Evaluated,
}

impl ComponentField {
    pub fn number(name: impl Into<String>, value: f64) -> Self {
        Self {
            name: name.into(),
            value: Evaluated::Number(value),
        }
    }
}

/// An actor's components, in the order the editor shows them. Kept as a list
/// rather than a map so the inspector has a stable order to draw, and so a
/// component's name can live on the component itself.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Schema)]
#[serde(transparent)]
pub struct Components(pub Vec<ActorComponent>);

/// The first component of a kind, told by its variant: these are asked for every
/// actor every tick, where comparing names adds up.
macro_rules! first {
    ($components:expr, $kind:ident) => {
        $components
            .0
            .iter()
            .find(|component| matches!(component, ActorComponent::$kind { .. }))
    };
}

impl Components {
    /// The components a freshly made actor has: somewhere to stand, something
    /// to draw, and drawn. A body is added when the actor needs one.
    pub fn new(visual: Visual) -> Self {
        Self(vec![
            ActorComponent::Place {
                placement: Placement::default(),
            },
            ActorComponent::Look { visual },
            ActorComponent::Render {
                visible: true,
                layer: 0,
            },
        ])
    }

    pub fn iter(&self) -> impl Iterator<Item = &ActorComponent> {
        self.0.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut ActorComponent> {
        self.0.iter_mut()
    }

    pub fn get(&self, name: &str) -> Option<&ActorComponent> {
        self.0.iter().find(|component| component.name() == name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut ActorComponent> {
        self.0.iter_mut().find(|component| component.name() == name)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Adds `component`, replacing one of the same name. Returns whether it
    /// was new. A [`ActorComponent::Collider`] is repeatable, so it replaces the
    /// collider with the same id and otherwise joins the list. A
    /// [`ActorComponent::Script`] is repeatable by path, so one actor can run
    /// several scripts in list order.
    pub fn insert(&mut self, component: ActorComponent) -> bool {
        if let ActorComponent::Collider { collider } = &component {
            let id = collider.id.clone();
            return match self
                .0
                .iter_mut()
                .find(|slot| slot.collider_id() == Some(&id))
            {
                Some(slot) => {
                    *slot = component;
                    false
                }
                None => {
                    self.0.push(component);
                    true
                }
            };
        }
        if let ActorComponent::Script { path } = &component {
            let path = path.clone();
            return match self.0.iter_mut().find(|slot| match slot {
                ActorComponent::Script { path: other } => *other == path,
                _ => false,
            }) {
                Some(slot) => {
                    *slot = component;
                    false
                }
                None => {
                    self.0.push(component);
                    true
                }
            };
        }
        if let ActorComponent::Constraint { constraint } = &component {
            let id = constraint.id.clone();
            return match self
                .0
                .iter_mut()
                .find(|slot| slot.constraint_id() == Some(&id))
            {
                Some(slot) => {
                    *slot = component;
                    false
                }
                None => {
                    self.0.push(component);
                    true
                }
            };
        }
        match self.get_mut(component.name()) {
            Some(slot) => {
                *slot = component;
                false
            }
            None => {
                self.0.push(component);
                true
            }
        }
    }

    /// Drops the named component. The required one stays; everything else
    /// goes, and reads of it fall back to its default. A name that more than
    /// one component answers to (several colliders, several scripts) removes
    /// nothing: use [`Components::remove_collider`] or
    /// [`Components::remove_script`].
    pub fn remove(&mut self, name: &str) -> bool {
        if self.count(name) > 1 {
            return false;
        }
        let Some(index) = self
            .0
            .iter()
            .position(|component| component.name() == name && !component.is_required())
        else {
            return false;
        };
        self.0.remove(index);
        true
    }

    /// How many components answer to `name`.
    pub fn count(&self, name: &str) -> usize {
        self.0.iter().filter(|c| c.name() == name).count()
    }

    /// The one component called `name`. A name more than one component answers
    /// to is an error that says to address it by id, never the first match.
    pub fn unique(&self, name: &str) -> Result<Option<&ActorComponent>, String> {
        match self.count(name) {
            0 => Ok(None),
            1 => Ok(self.get(name)),
            n => Err(format!(
                "This actor has {n} \"{name}\" components; address one by its id"
            )),
        }
    }

    /// Every collider, in list order.
    pub fn colliders(&self) -> impl Iterator<Item = &ColliderSpec> {
        self.0.iter().filter_map(|c| match c {
            ActorComponent::Collider { collider } => Some(collider),
            _ => None,
        })
    }

    pub fn collider(&self, id: &ColliderId) -> Option<&ColliderSpec> {
        self.colliders().find(|c| &c.id == id)
    }

    pub fn collider_mut(&mut self, id: &ColliderId) -> Option<&mut ColliderSpec> {
        self.0.iter_mut().find_map(|c| match c {
            ActorComponent::Collider { collider } if &collider.id == id => Some(collider),
            _ => None,
        })
    }

    /// Takes the collider with `id` off. Returns whether there was one.
    pub fn remove_collider(&mut self, id: &ColliderId) -> bool {
        let Some(index) = self.0.iter().position(|c| c.collider_id() == Some(id)) else {
            return false;
        };
        self.0.remove(index);
        true
    }

    /// Every constraint, in list order.
    pub fn constraints(&self) -> impl Iterator<Item = &ConstraintSpec> {
        self.0.iter().filter_map(|c| match c {
            ActorComponent::Constraint { constraint } => Some(constraint),
            _ => None,
        })
    }

    pub fn constraint(&self, id: &ConstraintId) -> Option<&ConstraintSpec> {
        self.constraints().find(|c| &c.id == id)
    }

    /// Takes the constraint with `id` off. Returns whether there was one.
    pub fn remove_constraint(&mut self, id: &ConstraintId) -> bool {
        let Some(index) = self.0.iter().position(|c| c.constraint_id() == Some(id)) else {
            return false;
        };
        self.0.remove(index);
        true
    }

    /// The Rigidbody, if the actor has one.
    pub fn rigidbody(&self) -> Option<&RigidbodySpec> {
        self.0.iter().find_map(|c| match c {
            ActorComponent::Rigidbody { rigidbody } => Some(rigidbody),
            _ => None,
        })
    }

    pub fn deformable_surface(&self) -> Option<&DeformableSurface> {
        self.0.iter().find_map(|c| match c {
            ActorComponent::DeformableSurface { surface } => Some(surface),
            _ => None,
        })
    }

    /// The CharacterController, if the actor has one.
    pub fn character_controller(&self) -> Option<&CharacterControllerSpec> {
        self.0.iter().find_map(|c| match c {
            ActorComponent::CharacterController { controller } => Some(controller),
            _ => None,
        })
    }

    /// The CharacterMotor, if the actor has one.
    pub fn character_motor(&self) -> Option<&CharacterMotorSpec> {
        self.0.iter().find_map(|c| match c {
            ActorComponent::CharacterMotor { motor } => Some(motor),
            _ => None,
        })
    }

    /// The PlayerCamera, if the actor has one.
    pub fn player_camera(&self) -> Option<&PlayerCameraSpec> {
        self.0.iter().find_map(|c| match c {
            ActorComponent::PlayerCamera { player_camera } => Some(player_camera),
            _ => None,
        })
    }

    // ─── The built-ins, as the rest of the engine reads them ───────────────

    /// What the actor looks like, or `None` when it has no `Look` - a
    /// positioned actor its blocks can still drive, with nothing to draw.
    pub fn visual(&self) -> Option<&Visual> {
        match first!(self, Look) {
            Some(ActorComponent::Look { visual }) => Some(visual),
            _ => None,
        }
    }

    pub fn set_visual(&mut self, visual: Visual) {
        self.insert(ActorComponent::Look { visual });
    }

    pub fn placement(&self) -> Placement {
        match first!(self, Place) {
            Some(ActorComponent::Place { placement }) => *placement,
            _ => Placement::default(),
        }
    }

    /// The actor's placement, adding a default `Place` first if it somehow
    /// has none.
    pub fn placement_mut(&mut self) -> &mut Placement {
        if !self.contains("Place") {
            self.0.insert(
                0,
                ActorComponent::Place {
                    placement: Placement::default(),
                },
            );
        }
        match self.get_mut("Place") {
            Some(ActorComponent::Place { placement }) => placement,
            _ => unreachable!("just inserted"),
        }
    }

    pub fn set_placement(&mut self, placement: Placement) {
        *self.placement_mut() = placement;
    }

    /// The actor's physics, or the inert default when it has no `Body`.
    pub fn physics(&self) -> Physics {
        match first!(self, Body) {
            Some(ActorComponent::Body { physics }) => *physics,
            _ => Physics::default(),
        }
    }

    pub fn set_physics(&mut self, physics: Physics) {
        self.insert(ActorComponent::Body { physics });
    }

    pub fn joint(&self) -> Option<&JointSpec> {
        match first!(self, Joint) {
            Some(ActorComponent::Joint { joint }) => Some(joint),
            _ => None,
        }
    }

    pub fn brain(&self) -> Option<&BrainSpec> {
        match first!(self, Brain) {
            Some(ActorComponent::Brain { brain }) => Some(brain),
            _ => None,
        }
    }

    /// The job one character at a time can do at the actor, if there is one.
    pub fn job_spot(&self) -> Option<&crate::ai::jobs::JobSpotSpec> {
        match first!(self, JobSpot) {
            Some(ActorComponent::JobSpot { job_spot }) => Some(job_spot),
            _ => None,
        }
    }

    /// The one-at-a-time opening the actor marks, if it does.
    pub fn passage(&self) -> Option<&crate::ai::passage::PassageSpec> {
        match first!(self, Passage) {
            Some(ActorComponent::Passage { passage }) => Some(passage),
            _ => None,
        }
    }

    /// How the actor finds its way over real ground, if it does.
    pub fn pathfinder(&self) -> Option<&crate::nav::agent::PathfinderSpec> {
        match first!(self, Pathfinder) {
            Some(ActorComponent::Pathfinder { pathfinder }) => Some(pathfinder),
            _ => None,
        }
    }

    /// The way across from the actor to another, if there is one.
    pub fn crossing(&self) -> Option<&crate::nav::agent::CrossingSpec> {
        match first!(self, Crossing) {
            Some(ActorComponent::Crossing { crossing }) => Some(crossing),
            _ => None,
        }
    }

    /// How the actor carries characters between stops, if it does.
    pub fn moving_deck(&self) -> Option<&crate::nav::agent::MovingDeckSpec> {
        match first!(self, MovingDeck) {
            Some(ActorComponent::MovingDeck { moving_deck }) => Some(moving_deck),
            _ => None,
        }
    }

    /// The moving deck characters get on and off at the actor, if any.
    pub fn deck_stop(&self) -> Option<&crate::nav::agent::DeckStopSpec> {
        match first!(self, DeckStop) {
            Some(ActorComponent::DeckStop { deck_stop }) => Some(deck_stop),
            _ => None,
        }
    }

    /// Whether the actor is drawn. An actor with no `Render` is visible.
    pub fn visible(&self) -> bool {
        match first!(self, Render) {
            Some(ActorComponent::Render { visible, .. }) => *visible,
            _ => true,
        }
    }

    pub fn set_visible(&mut self, visible: bool) {
        let layer = self.layer();
        self.insert(ActorComponent::Render { visible, layer });
    }

    /// The 2D sort layer. An actor with no `Render` sorts on layer 0.
    pub fn layer(&self) -> i32 {
        match first!(self, Render) {
            Some(ActorComponent::Render { layer, .. }) => *layer,
            _ => 0,
        }
    }

    pub fn set_layer(&mut self, layer: i32) {
        let visible = self.visible();
        self.insert(ActorComponent::Render { visible, layer });
    }

    /// The surface material, if the actor carries one.
    pub fn material(&self) -> Option<&SurfaceMaterial> {
        match first!(self, Material) {
            Some(ActorComponent::Material { material, .. }) => Some(material),
            _ => None,
        }
    }

    /// The particle emitter, if the actor carries one.
    pub fn emitter(&self) -> Option<&ParticleSpec> {
        match first!(self, Emitter) {
            Some(ActorComponent::Emitter { emitter }) => Some(emitter),
            _ => None,
        }
    }

    /// The motion trail, if the actor carries one.
    pub fn trail(&self) -> Option<&TrailSpec> {
        match first!(self, Trail) {
            Some(ActorComponent::Trail { trail }) => Some(trail),
            _ => None,
        }
    }

    /// The volume, if the actor carries one.
    pub fn volume(&self) -> Option<&VolumeSpec> {
        match first!(self, Volume) {
            Some(ActorComponent::Volume { volume }) => Some(volume),
            _ => None,
        }
    }

    /// The light probe, if the actor carries one.
    pub fn probe(&self) -> Option<&ProbeSpec> {
        match first!(self, Probe) {
            Some(ActorComponent::Probe { probe }) => Some(probe),
            _ => None,
        }
    }

    /// The terrain, if the actor carries one.
    pub fn terrain(&self) -> Option<&TerrainSpec> {
        match first!(self, Terrain) {
            Some(ActorComponent::Terrain { terrain }) => Some(terrain),
            _ => None,
        }
    }

    /// The road, river or the like swept along the actor's knots.
    pub fn corridor(&self) -> Option<&crate::corridor::Corridor> {
        match first!(self, Corridor) {
            Some(ActorComponent::Corridor { corridor }) => Some(corridor),
            _ => None,
        }
    }

    pub fn corridor_mut(&mut self) -> Option<&mut crate::corridor::Corridor> {
        match self.get_mut("Corridor") {
            Some(ActorComponent::Corridor { corridor }) => Some(corridor),
            _ => None,
        }
    }

    /// What was adopted from a capture onto the actor, if something was.
    pub fn captured(&self) -> Option<&crate::captured::Captured> {
        match first!(self, Captured) {
            Some(ActorComponent::Captured { captured }) => Some(captured),
            _ => None,
        }
    }

    /// What grows this actor's land, if something does.
    pub fn worldgen(&self) -> Option<&crate::worldgen::Worldgen> {
        match first!(self, Worldgen) {
            Some(ActorComponent::Worldgen { worldgen }) => Some(worldgen),
            _ => None,
        }
    }

    /// The pivot it is carried on, if it has one.
    pub fn needle(&self) -> Option<&crate::curved::NeedleSpec> {
        match first!(self, Needle) {
            Some(ActorComponent::Needle { needle }) => Some(needle),
            _ => None,
        }
    }

    /// How it goes through curved space, if it does.
    pub fn space_mover(&self) -> Option<&crate::curved::free::MoverSpec> {
        match first!(self, SpaceMover) {
            Some(ActorComponent::SpaceMover { mover }) => Some(mover),
            _ => None,
        }
    }

    /// How it drifts in curved space, if it does.
    pub fn space_prop(&self) -> Option<&crate::curved::free::PropSpec> {
        match first!(self, SpaceProp) {
            Some(ActorComponent::SpaceProp { prop }) => Some(prop),
            _ => None,
        }
    }

    /// The machine whose parts the actor joins up, if it does.
    pub fn machine(&self) -> Option<&crate::machine::MachineSpec> {
        match first!(self, Machine) {
            Some(ActorComponent::Machine { machine }) => Some(machine),
            _ => None,
        }
    }

    pub fn machine_mut(&mut self) -> Option<&mut crate::machine::MachineSpec> {
        match self.get_mut("Machine") {
            Some(ActorComponent::Machine { machine }) => Some(machine),
            _ => None,
        }
    }

    /// The water, if the actor carries some.
    pub fn water(&self) -> Option<&WaterSpec> {
        match first!(self, Water) {
            Some(ActorComponent::Water { water }) => Some(water),
            _ => None,
        }
    }

    /// How the actor floats, if it does.
    pub fn buoyancy(&self) -> Option<&BuoyancySpec> {
        match first!(self, Buoyancy) {
            Some(ActorComponent::Buoyancy { buoyancy }) => Some(buoyancy),
            _ => None,
        }
    }

    /// How a VR hand holds the actor, if one can.
    pub fn grabbable(&self) -> Option<&crate::grab::GrabbableSpec> {
        match first!(self, Grabbable) {
            Some(ActorComponent::Grabbable { grabbable }) => Some(grabbable),
            _ => None,
        }
    }

    /// How a headset plays the actor, if one can.
    pub fn vr_player(&self) -> Option<&crate::vr_player::VrPlayerSpec> {
        match first!(self, VrPlayer) {
            Some(ActorComponent::VrPlayer { vr_player }) => Some(vr_player),
            _ => None,
        }
    }

    /// How a headset's sticks move the actor, if they do.
    pub fn vr_sticks(&self) -> Option<&crate::vr_player::VrSticksSpec> {
        match first!(self, VrSticks) {
            Some(ActorComponent::VrSticks { vr_sticks }) => Some(vr_sticks),
            _ => None,
        }
    }

    /// Which of the VR player's hands wears the actor, if one does.
    pub fn vr_worn(&self) -> Option<&crate::grab::VrWornSpec> {
        match first!(self, VrWorn) {
            Some(ActorComponent::VrWorn { vr_worn }) => Some(vr_worn),
            _ => None,
        }
    }

    /// How the actor holds water, if it does.
    pub fn moisture(&self) -> Option<&crate::material_flow::MoistureSpec> {
        match first!(self, Moisture) {
            Some(ActorComponent::Moisture { moisture }) => Some(moisture),
            _ => None,
        }
    }

    /// The parallax layer, if the actor is one.
    pub fn parallax(&self) -> Option<&ParallaxSpec> {
        match first!(self, Parallax) {
            Some(ActorComponent::Parallax { parallax }) => Some(parallax),
            _ => None,
        }
    }

    /// Whether this actor opted into surviving scene switches: a `Persist`
    /// component, authored or attached mid-run.
    pub fn persists(&self) -> bool {
        self.contains("Persist")
    }

    /// The room, if the actor is one.
    pub fn room(&self) -> Option<&RoomSpec> {
        match first!(self, Room) {
            Some(ActorComponent::Room { room }) => Some(room),
            _ => None,
        }
    }

    /// The light, if the actor carries one.
    pub fn light(&self) -> Option<&LightSpec> {
        match first!(self, Light) {
            Some(ActorComponent::Light { light }) => Some(light),
            _ => None,
        }
    }

    /// The 2D light, if the actor carries one.
    pub fn light2d(&self) -> Option<&Light2dSpec> {
        match first!(self, Light2d) {
            Some(ActorComponent::Light2d { light2d }) => Some(light2d),
            _ => None,
        }
    }

    /// The conveyor belt, if the actor is one.
    pub fn conveyor(&self) -> Option<&crate::movers::ConveyorSpec> {
        match first!(self, Conveyor) {
            Some(ActorComponent::Conveyor { conveyor }) => Some(conveyor),
            _ => None,
        }
    }

    /// The sound zone, if the actor is one.
    pub fn sound_zone(&self) -> Option<&crate::soundscape::SoundZoneSpec> {
        match first!(self, SoundZone) {
            Some(ActorComponent::SoundZone { zone }) => Some(zone),
            _ => None,
        }
    }

    /// The encounter zone (bounds, spec and persistent id), if carried.
    pub fn encounter_zone(
        &self,
    ) -> Option<(
        &crate::encounter::EncounterBounds,
        &crate::encounter::EncounterZoneSpec,
        &str,
    )> {
        match first!(self, EncounterZone) {
            Some(ActorComponent::EncounterZone {
                bounds,
                zone,
                zone_id,
            }) => Some((bounds, zone, zone_id.as_str())),
            _ => None,
        }
    }

    /// Mutable reference to the actor's encounter zone component.
    pub fn encounter_zone_mut(
        &mut self,
    ) -> Option<(
        &mut crate::encounter::EncounterBounds,
        &mut crate::encounter::EncounterZoneSpec,
        &mut String,
    )> {
        self.0.iter_mut().find_map(|c| match c {
            ActorComponent::EncounterZone {
                bounds,
                zone,
                zone_id,
            } => Some((bounds, zone, zone_id)),
            _ => None,
        })
    }

    /// The hurt volume, if the actor is one.
    pub fn hazard(&self) -> Option<&crate::movers::HazardSpec> {
        match first!(self, Hazard) {
            Some(ActorComponent::Hazard { hazard }) => Some(hazard),
            _ => None,
        }
    }

    /// The authored flipbooks and states, if the actor carries them.
    pub fn animation(&self) -> Option<&AnimationSpec> {
        match first!(self, Animation) {
            Some(ActorComponent::Animation { animation }) => Some(animation),
            _ => None,
        }
    }

    /// The 2D sprite dials, if the actor carries them.
    pub fn sprite(&self) -> Option<&SpriteSpec> {
        match first!(self, Sprite) {
            Some(ActorComponent::Sprite { sprite }) => Some(sprite),
            _ => None,
        }
    }

    pub fn camera(&self) -> Option<&CameraAttach> {
        match first!(self, Camera) {
            Some(ActorComponent::Camera { camera }) => Some(camera),
            _ => None,
        }
    }

    /// The script file this actor runs, if any. An actor may now carry
    /// several scripts, run in list order; this is the first one, kept for
    /// callers that predate multiples.
    pub fn script(&self) -> Option<&str> {
        match first!(self, Script) {
            Some(ActorComponent::Script { path }) => Some(path),
            _ => None,
        }
    }

    /// Every script file this actor runs, in the order their `start`, `event`
    /// and `tick` entry points run.
    pub fn scripts(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|component| match component {
            ActorComponent::Script { path } => Some(path.as_str()),
            _ => None,
        })
    }

    /// Takes the script naming `path` off. Returns whether there was one.
    pub fn remove_script(&mut self, path: &str) -> bool {
        let Some(index) = self.0.iter().position(|component| match component {
            ActorComponent::Script { path: other } => other == path,
            _ => false,
        }) else {
            return false;
        };
        self.0.remove(index);
        true
    }

    /// Moves the script naming `path` to `index`, keeping the rest in order.
    /// Returns false when there is no such script.
    pub fn move_script(&mut self, path: &str, index: usize) -> bool {
        let Some(from) = self.0.iter().position(|component| match component {
            ActorComponent::Script { path: other } => other == path,
            _ => false,
        }) else {
            return false;
        };
        let component = self.0.remove(from);
        // Clamp into the script run, not the whole list: the order that
        // matters is scripts against scripts.
        let mut slots: Vec<usize> = self
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, c)| matches!(c, ActorComponent::Script { .. }).then_some(i))
            .collect();
        slots.push(self.0.len());
        let at = slots
            .get(index.min(slots.len().saturating_sub(1)))
            .copied()
            .unwrap_or(self.0.len());
        let at = at.min(self.0.len());
        self.0.insert(at, component);
        true
    }

    /// The actor this one hangs off, by id, if any.
    pub fn parent(&self) -> Option<&str> {
        match first!(self, Parent) {
            Some(ActorComponent::Parent { parent, .. }) if !parent.is_empty() => Some(parent),
            _ => None,
        }
    }

    /// Where this actor stands in its parent's frame, if it was authored
    /// that way. Nothing reads it without a parent to read it against.
    pub fn parent_offset(&self) -> Option<[f32; 3]> {
        match first!(self, Parent) {
            Some(ActorComponent::Parent { parent, offset }) if !parent.is_empty() => *offset,
            _ => None,
        }
    }

    /// Hangs the actor off `parent`, or takes it off whatever it was on when
    /// `parent` is empty. An offset already authored stays: it is about where
    /// the child stands, not about which actor it hangs off.
    pub fn set_parent(&mut self, parent: &str) {
        if parent.is_empty() {
            self.remove("Parent");
            return;
        }
        let offset = self.parent_offset();
        self.insert(ActorComponent::Parent {
            parent: parent.to_string(),
            offset,
        });
    }

    /// Places the actor in its parent's frame, or puts it back in world
    /// coordinates with `None`. Silent without a parent to stand against.
    pub fn set_parent_offset(&mut self, offset: Option<[f32; 3]>) {
        let Some(parent) = self.parent().map(str::to_string) else {
            return;
        };
        self.insert(ActorComponent::Parent { parent, offset });
    }

    // ─── Plugin components ──────────────────────────────────────────────────

    /// Every component a plugin owns.
    pub fn plugin_records(&self) -> impl Iterator<Item = &PluginRecord> {
        self.0.iter().filter_map(|component| match component {
            ActorComponent::Plugin { record } => Some(record),
            _ => None,
        })
    }

    /// One plugin component by its `plugin/type` name.
    pub fn plugin_record(&self, name: &str) -> Option<&PluginRecord> {
        self.plugin_records().find(|record| record.name() == name)
    }

    // ─── Custom components ─────────────────────────────────────────────────

    /// Every custom component, by name, with its fields - what the runtime
    /// puts on the entity and the blocks read back.
    pub fn custom(&self) -> impl Iterator<Item = (&str, &[ComponentField])> {
        self.0.iter().filter_map(|component| match component {
            ActorComponent::Custom { name, fields } => Some((name.as_str(), fields.as_slice())),
            _ => None,
        })
    }

    /// One field of one custom component.
    pub fn field(&self, component: &str, field: &str) -> Option<&Evaluated> {
        match self.get(component) {
            Some(ActorComponent::Custom { fields, .. }) => fields
                .iter()
                .find(|candidate| candidate.name == field)
                .map(|candidate| &candidate.value),
            _ => None,
        }
    }

    /// Writes a field of an existing custom component, adding the field if it
    /// isn't declared yet. Returns false when there's no such component -
    /// only the editor creates components, so a block can't conjure one.
    pub fn set_field(&mut self, component: &str, field: &str, value: Evaluated) -> bool {
        let Some(ActorComponent::Custom { fields, .. }) = self.get_mut(component) else {
            return false;
        };
        match fields.iter_mut().find(|candidate| candidate.name == field) {
            Some(slot) => slot.value = value,
            None => fields.push(ComponentField {
                name: field.to_string(),
                value,
            }),
        }
        true
    }

    /// An unused custom-component name based on `base`, never colliding with
    /// a built-in - `"Health"`, then `"Health 2"`.
    pub fn unique_custom_name(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "Component" } else { base };
        let taken =
            |name: &str| BUILT_IN_NAMES.contains(&name) || self.0.iter().any(|c| c.name() == name);
        if !taken(base) {
            return base.to_string();
        }
        (2..)
            .map(|n| format!("{base} {n}"))
            .find(|candidate| !taken(candidate))
            .expect("an unused name always exists")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::BodyKind;

    fn rect() -> Visual {
        Visual::Rect {
            color: "#4C97FF".to_string(),
            size: [10.0, 10.0],
        }
    }

    #[test]
    fn a_missing_component_reads_as_its_default() {
        let mut components = Components::new(rect());
        assert_eq!(components.physics().body, BodyKind::None);
        assert!(components.visible());
        assert!(components.visual().is_some());

        components.remove("Look");
        components.remove("Render");
        assert!(components.visual().is_none());
        // Nothing to draw isn't the same as hidden: `Render` is about a
        // visual that exists.
        assert!(components.visible());
    }

    #[test]
    fn the_place_component_cant_be_removed() {
        let mut components = Components::new(rect());
        assert!(!components.remove("Place"));
        assert!(components.contains("Place"));
    }

    #[test]
    fn inserting_replaces_a_component_of_the_same_name() {
        let mut components = Components::new(rect());
        assert!(components.insert(ActorComponent::Body {
            physics: Physics {
                body: BodyKind::Dynamic,
                ..Physics::default()
            },
        }));
        assert!(!components.insert(ActorComponent::Body {
            physics: Physics {
                body: BodyKind::Static,
                ..Physics::default()
            },
        }));
        assert_eq!(components.physics().body, BodyKind::Static);
        assert_eq!(components.0.len(), 4);
    }

    #[test]
    fn scripts_stack_in_order_and_move_keeps_the_rest() {
        let mut components = Components::new(rect());
        assert!(components.insert(ActorComponent::Script {
            path: "assets/scripts/a.rs".to_string()
        }));
        assert!(components.insert(ActorComponent::Script {
            path: "assets/scripts/b.rs".to_string()
        }));
        // Same path replaces in place, not another slot.
        assert!(!components.insert(ActorComponent::Script {
            path: "assets/scripts/a.rs".to_string()
        }));
        assert_eq!(
            components.scripts().collect::<Vec<_>>(),
            vec!["assets/scripts/a.rs", "assets/scripts/b.rs"]
        );
        assert_eq!(components.script(), Some("assets/scripts/a.rs"));
        // Generic remove refuses multiples; the path one removes one slot.
        assert!(!components.remove("Script"));
        assert!(components.move_script("assets/scripts/b.rs", 0));
        assert_eq!(
            components.scripts().collect::<Vec<_>>(),
            vec!["assets/scripts/b.rs", "assets/scripts/a.rs"]
        );
        assert!(components.remove_script("assets/scripts/b.rs"));
        assert_eq!(
            components.scripts().collect::<Vec<_>>(),
            vec!["assets/scripts/a.rs"]
        );
        assert!(!components.remove_script("assets/scripts/b.rs"));
    }

    #[test]
    fn a_block_writes_an_existing_custom_component_and_no_other() {
        let mut components = Components::new(rect());
        components.insert(ActorComponent::Custom {
            name: "Health".to_string(),
            fields: vec![ComponentField::number("hp", 3.0)],
        });

        assert!(components.set_field("Health", "hp", Evaluated::Number(1.0)));
        assert_eq!(
            components.field("Health", "hp"),
            Some(&Evaluated::Number(1.0))
        );
        // A field nobody declared is added; a component nobody declared isn't.
        assert!(components.set_field("Health", "armour", Evaluated::Number(2.0)));
        assert!(!components.set_field("Mana", "amount", Evaluated::Number(2.0)));
        assert!(components.field("Mana", "amount").is_none());
    }

    #[test]
    fn a_custom_name_never_collides_with_a_built_in_or_another_component() {
        let mut components = Components::new(rect());
        assert_eq!(components.unique_custom_name("Body"), "Body 2");
        components.insert(ActorComponent::Custom {
            name: "Health".to_string(),
            fields: Vec::new(),
        });
        assert_eq!(components.unique_custom_name("Health"), "Health 2");
        assert_eq!(components.unique_custom_name("  "), "Component");
    }

    #[test]
    fn a_component_reads_as_its_tagged_json_shape() {
        let json = serde_json::to_value(ActorComponent::Camera {
            camera: CameraAttach {
                view: CameraView::ThirdPerson,
                ..CameraAttach::default()
            },
        })
        .unwrap();
        assert_eq!(json["component"], "Camera");
        assert_eq!(json["camera"]["view"], "ThirdPerson");
    }

    #[test]
    fn a_bare_light_reads_as_a_bulb_and_its_cone_stays_a_cone() {
        let component: ActorComponent =
            serde_json::from_str(r#"{"component":"Light","light":{"kind":"Spot"}}"#).unwrap();
        let ActorComponent::Light { light } = component else {
            panic!("not a light");
        };
        assert_eq!(light.kind, LightKind::Spot);
        assert_eq!(light.intensity, 800.0);
        let wide = LightSpec {
            inner_angle: 120.0,
            outer_angle: 10.0,
            ..LightSpec::default()
        };
        let (inner, outer) = wide.cone();
        assert!(inner <= outer);
        assert!(outer < std::f32::consts::FRAC_PI_2);
    }
}
