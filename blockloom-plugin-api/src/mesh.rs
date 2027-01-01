//! A mesh a plugin asks the world to draw: the mesh submission service.
//!
//! Plain flat arrays, so a module of any tier can build one without a Bevy
//! type in sight. The world owns what the mesh becomes (an entity, a GPU
//! buffer, an optional collider); the plugin names it and can replace or
//! remove it by that name.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The most vertices one submitted mesh may hold.
pub const MAX_VERTICES: usize = 262_144;
/// The most images one texture array may stack.
pub const MAX_TEXTURE_LAYERS: usize = 256;

/// What a solid mesh collides as. A trimesh is exact and for fixed things; a
/// convex hull or a box is cheaper and what a moving thing wants.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColliderKind {
    #[default]
    Trimesh,
    /// A trimesh for ground built from many pieces, like voxel sections. Its
    /// shared inner edges are smoothed so a body sliding over a seam between
    /// two faces does not catch on it. It is one-sided: faces must wind
    /// counter-clockwise seen from outside, or things pass through them.
    Terrain,
    ConvexHull,
    /// The mesh's axis-aligned bounding box.
    Aabb,
    /// Boxes and optional convex pieces in the body frame.
    /// Keeps hollow interiors and openings that one convex hull would close.
    Compound,
}

/// One box of a compound collider, in the mesh/body frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColliderBox {
    #[serde(default)]
    pub center: [f32; 3],
    #[serde(default)]
    pub half_extents: [f32; 3],
}

/// A stable attachment frame on a plugin member.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MeshSocket {
    /// Point in the member's body frame.
    pub anchor: [f32; 3],
    /// Unit frame rotation in the member's body frame. Its X axis is the
    /// hinge/slide axis.
    #[serde(default = "identity_rotation")]
    pub rotation: [f32; 4],
}

/// Stable identity and editable attachment frames for a plugin mesh member.
/// Shape-only revisions keep the same `incarnation` so the solver body and
/// its joints survive edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshMember {
    pub incarnation: u64,
    pub shape_revision: u64,
    /// Low corner of the authored grid in the body frame.
    #[serde(default)]
    pub grid_origin: [f32; 3],
    #[serde(default)]
    pub sockets: BTreeMap<String, MeshSocket>,
    /// Explicit centre of mass in the body frame, when the plugin sets one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub center_of_mass: Option<[f32; 3]>,
}

/// One endpoint of a plugin joint: a member incarnation and stable socket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshJointEnd {
    pub body: String,
    pub socket: String,
    pub incarnation: u64,
    pub shape_revision: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshJointKind {
    #[default]
    Fixed,
    Hinge,
    /// Translate along the socket axis. Travel and speed are in world units and units/s.
    Slider,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MeshJointLimit {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub min: f32,
    #[serde(default)]
    pub max: f32,
}

impl Default for MeshJointLimit {
    fn default() -> Self {
        Self {
            enabled: false,
            min: 0.0,
            max: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshJointMotorMode {
    #[default]
    Off,
    Velocity,
    Position,
}

fn default_stiffness() -> f32 {
    100.0
}

fn default_damping() -> f32 {
    10.0
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MeshJointMotor {
    #[serde(default)]
    pub mode: MeshJointMotorMode,
    #[serde(default)]
    pub target: f32,
    #[serde(default)]
    pub max_force: f32,
    #[serde(default = "default_stiffness")]
    pub stiffness: f32,
    #[serde(default = "default_damping")]
    pub damping: f32,
}

impl Default for MeshJointMotor {
    fn default() -> Self {
        Self {
            mode: MeshJointMotorMode::Off,
            target: 0.0,
            max_force: 0.0,
            stiffness: default_stiffness(),
            damping: default_damping(),
        }
    }
}

/// A native joint between two stable plugin member sockets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshJoint {
    pub name: String,
    pub a: MeshJointEnd,
    pub b: MeshJointEnd,
    #[serde(default)]
    pub kind: MeshJointKind,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub limit: MeshJointLimit,
    #[serde(default)]
    pub motor: MeshJointMotor,
    #[serde(default)]
    pub break_force: Option<f32>,
    #[serde(default)]
    pub break_torque: Option<f32>,
    #[serde(default)]
    pub enable_collision: bool,
}

fn yes() -> bool {
    true
}

impl MeshJoint {
    pub fn check(&self) -> Result<(), String> {
        let name = &self.name;
        if name.is_empty() || name.len() > 128 {
            return Err("a plugin joint needs a name of 1 to 128 characters".to_string());
        }
        for end in [&self.a, &self.b] {
            if end.body.is_empty() || end.socket.is_empty() {
                return Err(format!(
                    "plugin joint {name}: an endpoint needs a body and socket"
                ));
            }
            if end.incarnation == 0 {
                return Err(format!(
                    "plugin joint {name}: endpoint incarnations start at 1"
                ));
            }
        }
        if self.a.body == self.b.body && self.a.socket == self.b.socket {
            return Err(format!(
                "plugin joint {name}: both endpoints are the same body socket"
            ));
        }
        if self.enabled
            && self.motor.mode != MeshJointMotorMode::Off
            && self.kind == MeshJointKind::Fixed
        {
            return Err(format!(
                "Fixed plugin joint {name}: turn the motor off or choose a hinge or slider"
            ));
        }
        let finite = self.motor.target.is_finite()
            && self.motor.max_force.is_finite()
            && self.motor.stiffness.is_finite()
            && self.motor.damping.is_finite()
            && self.limit.min.is_finite()
            && self.limit.max.is_finite();
        if !finite
            || self.motor.max_force < 0.0
            || self.motor.stiffness < 0.0
            || self.motor.damping < 0.0
        {
            return Err(format!(
                "plugin joint {name}: motor values must be finite and non-negative"
            ));
        }
        if self.limit.enabled && self.limit.min > self.limit.max {
            return Err(format!(
                "Reversed limits on plugin joint {name}: put the smaller value first"
            ));
        }
        if self.limit.enabled
            && self.kind != MeshJointKind::Slider
            && (self.limit.min < -180.0 || self.limit.max > 180.0)
        {
            return Err(format!(
                "plugin joint {name}: a turn limit is ordered within -180 to 180 degrees"
            ));
        }
        for value in [self.break_force, self.break_torque].into_iter().flatten() {
            if !(value.is_finite() && value > 0.0) {
                return Err(format!(
                    "plugin joint {name}: a break threshold is above zero or omitted"
                ));
            }
        }
        Ok(())
    }
}

/// How a mesh's vertex alpha draws: opaque ignores it, cutout drops texels
/// under a half, translucent blends what is behind.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MeshBlend {
    #[default]
    Opaque,
    Cutout,
    Translucent,
    /// Depth-tested visual aid. Unlit and never casts a shadow.
    Guide,
}

impl MeshBlend {
    pub fn is_opaque(&self) -> bool {
        *self == MeshBlend::Opaque
    }
}

pub const MAX_MATERIAL_GROUPS: usize = 128;

/// Consecutive vertices and triangle indices sharing one surface on a body.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MaterialGroup {
    pub vertices: u32,
    pub indices: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emission: Option<[f32; 3]>,
    #[serde(default, skip_serializing_if = "MeshBlend::is_opaque")]
    pub blend: MeshBlend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub tile_texture: bool,
    /// Read the submission's shared array and per-vertex layer numbers.
    #[serde(default, skip_serializing_if = "is_false")]
    pub array: bool,
}

/// Optional details live outside MeshData so existing mesh literals still compile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshSubmission {
    #[serde(flatten)]
    pub data: MeshData,
    /// Repeat a single pixel-art tile without smoothing its texels.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tile_texture: bool,
    /// Forward lighting samples per texture-array UV tile. Zero keeps continuous lighting.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lighting_texels: u16,
    /// One point cloud per convex piece of a compound, in the body frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collider_hulls: Vec<Vec<[f32; 3]>>,
    /// When present, every triangle belongs to one group. Collision uses all groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub material_groups: Vec<MaterialGroup>,
}

impl From<MeshData> for MeshSubmission {
    fn from(data: MeshData) -> Self {
        Self {
            data,
            tile_texture: false,
            lighting_texels: 0,
            collider_hulls: Vec::new(),
            material_groups: Vec::new(),
        }
    }
}

/// Bound convex construction even for an untrusted mesh.
pub const MAX_COLLIDER_HULLS: usize = 4096;
pub const MAX_HULL_POINTS: usize = 32;

fn solid_hull(points: &[[f32; 3]]) -> bool {
    if !(4..=MAX_HULL_POINTS).contains(&points.len())
        || points.iter().flatten().any(|n| !n.is_finite())
    {
        return false;
    }
    // Measure width, area and thickness relative to the longest edge from p0.
    let delta = |p: &[f32; 3]| [0, 1, 2].map(|a| f64::from(p[a]) - f64::from(points[0][a]));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let longest = |a: &[f64; 3], b: &[f64; 3]| dot(*a, *a).total_cmp(&dot(*b, *b));
    let u = points.iter().map(delta).max_by(longest).unwrap();
    let cross = |v: [f64; 3]| {
        [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ]
    };
    let n = points.iter().map(delta).map(cross).max_by(longest).unwrap();
    let scale = dot(u, u);
    let area = dot(n, n);
    area > scale * scale * 1e-12
        && points
            .iter()
            .map(delta)
            .any(|v| dot(n, v).powi(2) > area * scale * 1e-12)
}

impl MeshSubmission {
    pub fn check(&self) -> Result<(), String> {
        if !self.collider_hulls.is_empty()
            && (!self.collider
                || self.collider_kind != ColliderKind::Compound
                || self.collider_hulls.len() > MAX_COLLIDER_HULLS
                || !self.collider_hulls.iter().all(|p| solid_hull(p)))
        {
            return Err(format!(
                "Invalid convex pieces in {}: use a compound with up to {MAX_COLLIDER_HULLS} solid hulls of 4 to {MAX_HULL_POINTS} finite points",
                self.name
            ));
        }
        self.data.check_geometry(!self.collider_hulls.is_empty())?;
        if self.material_groups.is_empty() {
            return Ok(());
        }
        if self
            .material_groups
            .iter()
            .any(|g| g.blend == MeshBlend::Guide)
        {
            return Err(
                "A guide cannot be part of a body: submit it as a separate visual mesh".into(),
            );
        }
        if self.body.is_none()
            || self.gpu.is_some()
            || self.texture.is_some()
            || self.material_groups.len() > MAX_MATERIAL_GROUPS
        {
            return Err(format!(
                "Invalid groups in {}: use at most {MAX_MATERIAL_GROUPS} materials on a body with CPU geometry and per-group textures",
                self.name
            ));
        }
        let mut vertex = 0usize;
        let mut index = 0usize;
        let invalid = || {
            format!(
                "Invalid material ranges in {}: partition the vertices and triangles in order, keeping indices inside each group",
                self.name
            )
        };
        for group in &self.material_groups {
            let end = vertex
                .checked_add(group.vertices as usize)
                .ok_or_else(invalid)?;
            let next = index
                .checked_add(group.indices as usize)
                .ok_or_else(invalid)?;
            if group.vertices < 3
                || group.indices == 0
                || !group.indices.is_multiple_of(3)
                || end > self.vertex_count()
                || next > self.indices.len()
                || self.indices[index..next]
                    .iter()
                    .any(|&i| !(vertex..end).contains(&(i as usize)))
            {
                return Err(invalid());
            }
            if group.emission.iter().flatten().any(|v| !v.is_finite())
                || group.array && self.texture_layers.is_empty()
                || group.tile_texture && group.texture.is_none()
                || group.texture.as_ref().is_some_and(|path| {
                    group.array || path.is_empty() || path.len() > 256 || self.uvs.is_empty()
                })
            {
                return Err(format!(
                    "Invalid surface on {}: use finite emission and either one UV texture or the shared array",
                    self.name
                ));
            }
            vertex = end;
            index = next;
        }
        if vertex != self.vertex_count() || index != self.indices.len() {
            return Err(invalid());
        }
        Ok(())
    }
}

impl std::ops::Deref for MeshSubmission {
    type Target = MeshData;

    fn deref(&self) -> &MeshData {
        &self.data
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshData {
    /// Names the mesh within its plugin; a later mesh with the same name
    /// replaces this one.
    pub name: String,
    /// x, y, z per vertex, in the mesh's own frame. This and the other
    /// vertex lists read as JSON numbers or as packed base64 (`packed`).
    #[serde(deserialize_with = "crate::packed::f32s")]
    pub positions: Vec<f32>,
    /// x, y, z per vertex, unit length.
    #[serde(deserialize_with = "crate::packed::f32s")]
    pub normals: Vec<f32>,
    /// Linear r, g, b, a per vertex, multiplied into the surface color.
    #[serde(deserialize_with = "crate::packed::f32s")]
    pub colors: Vec<f32>,
    /// Three per triangle, counter-clockwise from the front.
    #[serde(deserialize_with = "crate::packed::u32s")]
    pub indices: Vec<u32>,
    /// Where the mesh's origin stands in the world.
    #[serde(default)]
    pub origin: [f32; 3],
    /// Scene-linear HDR emission of the whole mesh; `None` for a lit surface
    /// that glows with nothing.
    #[serde(default)]
    pub emission: Option<[f32; 3]>,
    /// The surface's roughness.
    #[serde(default = "default_roughness")]
    pub roughness: f32,
    /// Dither crossfade duration for replacing or retiring visual-only meshes.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub transition_ms: u16,
    /// Whether the mesh is solid: a fixed collider over exactly these
    /// triangles.
    #[serde(default)]
    pub collider: bool,
    /// The shape of that collider; a trimesh unless the plugin says otherwise.
    #[serde(default)]
    pub collider_kind: ColliderKind,
    /// Boxes of a compound collider, in the mesh/body frame.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collider_boxes: Vec<ColliderBox>,
    /// Stable member identity, revision and sockets for editable physics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<MeshMember>,
    /// How the surface treats alpha; opaque unless the plugin says otherwise.
    #[serde(default, skip_serializing_if = "MeshBlend::is_opaque")]
    pub blend: MeshBlend,
    /// x, y per vertex, into `texture` when one is set. Empty when untextured.
    #[serde(
        default,
        deserialize_with = "crate::packed::f32s",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub uvs: Vec<f32>,
    /// Project asset path of the texture the uvs read (for example
    /// `assets/textures/grass_top.png`). The world loads it as the
    /// surface's base color map; without it the vertex colors draw alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub texture: Option<String>,
    /// Project asset paths stacked into one texture array; with it, `uvs`
    /// tile (they may run past 1) and `layers` picks each vertex's image.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texture_layers: Vec<String>,
    /// The `texture_layers` index per vertex. Empty without an array.
    #[serde(
        default,
        deserialize_with = "crate::packed::u32s",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub layers: Vec<u32>,
    /// Compute triangle output or persistent compact quads for direct rendering.
    /// CPU arrays remain the collision mesh and the rendering fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<GpuVertices>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<MeshBody>,
    /// The tile of the plugin's cave-culling grid this mesh draws, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cull_cell: Option<[i32; 3]>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuVertices {
    /// Compute buffer name; ignored when `quads` supplies persistent records.
    pub buffer: String,
    pub vertices: u32,
    /// Persistent quad records for direct raster decoding; CPU arrays still collide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quads: Option<CompactQuads>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
/// Two words per axis-aligned quad in a tile of at most 128 cells. Word zero
/// packs plane/u/v in three bytes, then axis*2+positive in three bits. Word one
/// packs width/height/palette index in three bytes; coordinates scale by `voxel`.
pub struct CompactQuads {
    pub records: Vec<[u32; 2]>,
    pub palette: Vec<[f32; 4]>,
    pub voxel: f32,
}

/// A movable mesh. Fixed meshes omit this field.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshBody {
    /// Ignored for a kinematic body.
    pub mass: f32,
    #[serde(default)]
    pub velocity: [f32; 3],
    #[serde(default)]
    pub angular_velocity: [f32; 3],
    #[serde(default = "identity_rotation")]
    pub rotation: [f32; 4],
    /// Moved only by the plugin's `mesh_pose` effects, never by forces: a deck
    /// or lift. Riders are carried with it; any collider kind fits.
    #[serde(default, skip_serializing_if = "is_false")]
    pub kinematic: bool,
}

/// A material transfer on one dynamic member. Zero after_tick binds a new body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshMass {
    pub version: u8,
    pub name: String,
    pub incarnation: u64,
    pub shape_revision: u64,
    pub material_revision: u64,
    pub after_tick: u64,
    pub mass: f32,
    pub center: [f32; 3],
    /// Symmetric inertia at the centre, in local kg m², xx yy zz xy xz yz.
    pub inertia: [f32; 6],
    /// World centre velocity in m/s and world spin in rad/s.
    pub velocity: [f32; 3],
    pub angular_velocity: [f32; 3],
}

impl MeshMass {
    pub fn check(&self) -> Result<(), String> {
        let valid_id = |id: u64| (1..(1_u64 << 53)).contains(&id);
        if self.version != 1
            || self.name.is_empty()
            || self.name.len() > 256
            || !valid_id(self.incarnation)
            || !valid_id(self.shape_revision)
            || !valid_id(self.material_revision)
            || !(0.001..=1e9).contains(&self.mass)
            || self
                .center
                .iter()
                .chain(&self.velocity)
                .chain(&self.angular_velocity)
                .any(|x| !x.is_finite() || x.abs() > 1e5)
            || self
                .inertia
                .iter()
                .any(|x| !x.is_finite() || x.abs() > 1e14)
        {
            return Err(
                "Invalid mesh mass: supply bounded version 1 moments and member revisions".into(),
            );
        }
        // A volume has positive second moments. This also checks the triangle inequalities.
        let [xx, yy, zz, xy, xz, yz] = self.inertia.map(f64::from);
        let trace = (xx + yy + zz) * 0.5;
        let [a, b, c] = [xx, yy, zz].map(|v| trace - v - trace * 1e-6);
        let d = a * b * c - a * yz * yz - b * xz * xz - c * xy * xy - 2. * xy * xz * yz;
        if trace < 1e-7 || a <= 0. || a * b <= xy * xy || d <= 0. {
            return Err("Nonphysical mesh inertia: use a nonsingular volume tensor at the local mass centre".into());
        }
        Ok(())
    }
}

/// Where a plugin moves one of its kinematic meshes this tick. The velocities
/// are what riders and checkpoints read; the world moves the mesh by the pose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshPose {
    pub name: String,
    pub position: [f32; 3],
    #[serde(default = "identity_rotation")]
    pub rotation: [f32; 4],
    #[serde(default)]
    pub velocity: [f32; 3],
    #[serde(default)]
    pub angular_velocity: [f32; 3],
}

impl MeshPose {
    pub fn check(&self) -> Result<(), String> {
        let name = &self.name;
        if name.is_empty() {
            return Err("a mesh pose needs the mesh's name".to_string());
        }
        if self
            .position
            .iter()
            .chain(&self.rotation)
            .chain(&self.velocity)
            .chain(&self.angular_velocity)
            .any(|v| !v.is_finite())
            || (self.rotation.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() > 1e-3
        {
            return Err(format!(
                "mesh pose {name}: finite numbers and a unit rotation, please"
            ));
        }
        Ok(())
    }
}

/// New texture coordinates for a mesh already drawn, one u, v per vertex of its
/// last submission. Geometry, material, collider and copies stay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeshUvs {
    pub name: String,
    #[serde(deserialize_with = "crate::packed::f32s")]
    pub uvs: Vec<f32>,
}

impl MeshUvs {
    pub fn check(&self) -> Result<(), String> {
        let name = &self.name;
        if name.is_empty() {
            return Err("Mesh UVs need the mesh's name".to_string());
        }
        if self.uvs.is_empty()
            || !self.uvs.len().is_multiple_of(2)
            || self.uvs.len() / 2 > MAX_VERTICES
            || self.uvs.iter().any(|v| !v.is_finite())
        {
            return Err(format!(
                "Mesh UVs for {name}: send finite u, v pairs for at most {MAX_VERTICES} vertices"
            ));
        }
        Ok(())
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u16) -> bool {
    *value == 0
}

fn identity_rotation() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}

fn default_roughness() -> f32 {
    0.9
}

impl MeshData {
    pub fn vertex_count(&self) -> usize {
        self.positions.len() / 3
    }

    /// Whether the arrays agree with each other and the world can draw them.
    pub fn check(&self) -> Result<(), String> {
        self.check_geometry(false)
    }

    fn check_geometry(&self, has_hulls: bool) -> Result<(), String> {
        let name = &self.name;
        if self.blend == MeshBlend::Guide
            && (self.collider
                || self.body.is_some()
                || self.gpu.is_some()
                || !self.texture_layers.is_empty())
        {
            return Err(format!(
                "Invalid guide {name}: use a visual CPU mesh without a collider or texture array"
            ));
        }
        if self.transition_ms > 500
            || (self.transition_ms > 0 && (self.collider || self.body.is_some()))
        {
            return Err(format!(
                "mesh {name}: transitions require a visual-only mesh and at most 500 ms"
            ));
        }
        if name.is_empty() {
            return Err("a mesh needs a name".to_string());
        }
        if let Some(gpu) = &self.gpu {
            crate::id::validate_type_id(&gpu.buffer)?;
            if let Some(quads) = &gpu.quads
                && (quads.records.len() * 6 != gpu.vertices as usize
                    || quads.palette.is_empty()
                    || quads.palette.len() > 256
                    || !quads.voxel.is_finite()
                    || quads.voxel <= 0.0
                    || quads.palette.iter().flatten().any(|v| !v.is_finite())
                    || quads.records.iter().any(|[r, m]| {
                        r >> 27 != 0
                            || m >> 24 != 0
                            || (r >> 24) & 7 > 5
                            || [0, 8, 16].iter().any(|s| (r >> s) & 255 > 128)
                            || [0, 8]
                                .iter()
                                .any(|s| !(1..=128).contains(&((m >> s) & 255)))
                            || ((r >> 8) & 255) + (m & 255) > 128
                            || ((r >> 16) & 255) + ((m >> 8) & 255) > 128
                            || ((m >> 16) & 255) as usize >= quads.palette.len()
                    }))
            {
                return Err(format!("mesh {name}: invalid compact quads"));
            }
            if gpu.vertices as usize > MAX_VERTICES
                || (gpu.vertices as usize) < self.indices.len()
                || gpu.vertices == 0
                || gpu.vertices % 3 != 0
            {
                return Err(format!("mesh {name}: invalid GPU vertex capacity"));
            }
        }
        if let Some(body) = &self.body
            && ((!body.kinematic && (!body.mass.is_finite() || body.mass <= 0.0))
                || body
                    .velocity
                    .iter()
                    .chain(&body.angular_velocity)
                    .any(|v| !v.is_finite())
                || body.rotation.iter().any(|v| !v.is_finite())
                || (body.rotation.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() > 1e-3
                || (!body.kinematic && self.collider_kind == ColliderKind::Trimesh)
                || self.collider_kind == ColliderKind::Terrain
                || !self.collider)
        {
            return Err(format!(
                "mesh {name}: a moving mesh needs a collider, and a dynamic one positive mass and a convex or compound shape"
            ));
        }
        if self.collider_kind == ColliderKind::Compound
            && self.collider
            && self.collider_boxes.is_empty()
            && !has_hulls
        {
            return Err(format!(
                "Empty compound on {name}: supply a box or solid hull"
            ));
        }
        if self.collider_kind != ColliderKind::Compound && !self.collider_boxes.is_empty() {
            return Err(format!(
                "mesh {name}: collider_boxes are only for a compound collider"
            ));
        }
        for part in &self.collider_boxes {
            if part
                .center
                .iter()
                .chain(&part.half_extents)
                .any(|v| !v.is_finite())
                || part.half_extents.iter().any(|v| *v <= 0.0)
            {
                return Err(format!(
                    "mesh {name}: compound collider boxes need finite centres and positive half extents"
                ));
            }
        }
        if let Some(member) = &self.member {
            if member.incarnation == 0 {
                return Err(format!("mesh {name}: a member incarnation starts at 1"));
            }
            if member
                .grid_origin
                .iter()
                .chain(member.center_of_mass.iter().flatten())
                .any(|v| !v.is_finite())
            {
                return Err(format!(
                    "mesh {name}: member origins and centres must be finite"
                ));
            }
            for (socket_name, socket) in &member.sockets {
                if socket_name.is_empty() || socket_name.len() > 64 {
                    return Err(format!("mesh {name}: socket names are 1 to 64 characters"));
                }
                if socket.anchor.iter().any(|v| !v.is_finite())
                    || socket.rotation.iter().any(|v| !v.is_finite())
                    || (socket.rotation.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() > 1e-3
                {
                    return Err(format!(
                        "mesh {name}: socket {socket_name} needs a finite anchor and unit rotation"
                    ));
                }
            }
        }
        let count = self.vertex_count();
        if !self.positions.len().is_multiple_of(3) {
            return Err(format!("mesh {name}: positions are not a multiple of 3"));
        }
        if count > MAX_VERTICES {
            return Err(format!(
                "mesh {name}: {count} vertices, at most {MAX_VERTICES}"
            ));
        }
        if self.normals.len() != count * 3 {
            return Err(format!("mesh {name}: one normal per vertex"));
        }
        if self.colors.len() != count * 4 {
            return Err(format!("mesh {name}: one rgba color per vertex"));
        }
        if !self.uvs.is_empty() && self.uvs.len() != count * 2 {
            return Err(format!("mesh {name}: one uv per vertex"));
        }
        if self.texture.is_some() && self.uvs.is_empty() {
            return Err(format!("mesh {name}: a texture needs uvs"));
        }
        if let Some(texture) = &self.texture
            && (texture.is_empty() || texture.len() > 256)
        {
            return Err(format!(
                "mesh {name}: a texture path needs 1 to 256 characters"
            ));
        }
        if self.texture_layers.is_empty() {
            if !self.layers.is_empty() {
                return Err(format!("mesh {name}: layers need texture_layers"));
            }
        } else if self.texture.is_some()
            || self.texture_layers.len() > MAX_TEXTURE_LAYERS
            || self
                .texture_layers
                .iter()
                .any(|t| t.is_empty() || t.len() > 256)
            || self.uvs.len() != count * 2
            || self.layers.len() != count
            || self
                .layers
                .iter()
                .any(|&l| l as usize >= self.texture_layers.len())
        {
            return Err(format!(
                "mesh {name}: a texture array needs uvs, one layer per vertex below \
                 its {MAX_TEXTURE_LAYERS} images, and no single texture"
            ));
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err(format!("mesh {name}: indices are not a multiple of 3"));
        }
        if let Some(bad) = self.indices.iter().find(|&&i| i as usize >= count) {
            return Err(format!("mesh {name}: index {bad} is past {count} vertices"));
        }
        let finite = self
            .positions
            .iter()
            .chain(&self.normals)
            .chain(&self.colors)
            .chain(&self.uvs)
            .chain(&self.origin)
            .chain(self.emission.iter().flatten())
            .chain([&self.roughness])
            .all(|v| v.is_finite());
        if !finite {
            return Err(format!("mesh {name}: a value is not finite"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guides_are_explicit_and_visual_only() {
        let mut m = triangle();
        let old = serde_json::to_value(&m).unwrap();
        assert!(old.get("blend").is_none());
        m.blend = MeshBlend::Guide;
        m.check().unwrap();
        let packet = serde_json::to_value(&m).unwrap();
        assert_eq!(packet["blend"], "guide");
        assert_eq!(serde_json::from_value::<MeshData>(packet).unwrap(), m);
        m.collider = true;
        assert!(m.check().unwrap_err().contains("visual"));
    }

    #[test]
    fn slider_travel_is_linear_and_fixed_joints_cannot_drive() {
        let mut command: MeshJoint = serde_json::from_value(serde_json::json!({
            "name":"lift", "kind":"slider",
            "a":{"body":"deck","socket":"pin","incarnation":1,"shape_revision":2},
            "b":{"body":"base","socket":"track","incarnation":1,"shape_revision":3},
            "limit":{"enabled":true,"min":-250,"max":210},
            "motor":{"mode":"position","target":-200,"max_force":360}
        }))
        .unwrap();
        assert_eq!(command.kind, MeshJointKind::Slider);
        command.check().unwrap();
        command.limit.min = 211.;
        assert!(command.check().is_err());
        command.limit.min = f32::NEG_INFINITY;
        assert!(command.check().is_err());
        command.limit.min = -1.;
        command.kind = MeshJointKind::Hinge;
        assert!(command.check().is_err());
        command.limit.max = 1.;
        command.check().unwrap();
        command.kind = MeshJointKind::Fixed;
        assert!(command.check().is_err());
        command.motor.mode = MeshJointMotorMode::Off;
        command.check().unwrap();
    }

    #[test]
    fn compound_hulls_have_volume_and_limits() {
        let mut mesh = MeshSubmission::from(triangle());
        mesh.data.collider = true;
        let tetra = vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        mesh.collider_hulls = vec![tetra.clone()];
        assert!(mesh.check().is_err());
        mesh.data.collider_kind = ColliderKind::Compound;
        mesh.check().unwrap();
        assert!(mesh.data.check().is_err());
        let saved = serde_json::to_value(&mesh).unwrap();
        assert_eq!(
            serde_json::from_value::<MeshSubmission>(saved).unwrap(),
            mesh
        );
        mesh.data.collider_boxes.push(ColliderBox {
            center: [0.; 3],
            half_extents: [0.5; 3],
        });
        mesh.check().unwrap();
        for bad in [
            vec![],
            tetra[..3].to_vec(),
            vec![[1.; 3]; 4],
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [2., 2., 0.]],
            vec![
                [0., 0., 0.],
                [1., 0., 0.],
                [0., 1., 0.],
                [0., 0., f32::INFINITY],
            ],
            vec![[1.; 3]; MAX_HULL_POINTS + 1],
        ] {
            mesh.collider_hulls = vec![tetra.clone(), bad];
            assert!(mesh.check().is_err());
        }
        mesh.collider_hulls = vec![tetra; MAX_COLLIDER_HULLS + 1];
        assert!(mesh.check().is_err());
    }

    #[test]
    fn material_ranges_cover_the_body_once_and_keep_local_indices() {
        let mut mesh = MeshSubmission::from(triangle());
        mesh.data.body = Some(MeshBody {
            mass: 1.,
            velocity: [0.; 3],
            angular_velocity: [0.; 3],
            rotation: [0., 0., 0., 1.],
            kinematic: true,
        });
        mesh.data.collider = true;
        mesh.data.positions.extend_from_within(..);
        mesh.data.normals.extend_from_within(..);
        mesh.data.colors.extend_from_within(..);
        mesh.data.indices.extend([3, 4, 5]);
        let group = MaterialGroup {
            vertices: 3,
            indices: 3,
            ..Default::default()
        };
        mesh.material_groups = vec![
            group.clone(),
            MaterialGroup {
                emission: Some([1., 2., 3.]),
                blend: MeshBlend::Translucent,
                ..group.clone()
            },
        ];
        mesh.check().unwrap();
        let saved = serde_json::to_value(&mesh).unwrap();
        assert_eq!(
            serde_json::from_value::<MeshSubmission>(saved).unwrap(),
            mesh
        );
        for bad in [
            MaterialGroup {
                vertices: u32::MAX,
                ..group.clone()
            },
            MaterialGroup {
                indices: u32::MAX,
                ..group.clone()
            },
            MaterialGroup {
                indices: 0,
                ..group.clone()
            },
            MaterialGroup {
                vertices: 2,
                ..group.clone()
            },
            MaterialGroup {
                emission: Some([f32::NAN; 3]),
                ..group.clone()
            },
            MaterialGroup {
                array: true,
                ..group.clone()
            },
            MaterialGroup {
                texture: Some("x".into()),
                ..group.clone()
            },
            MaterialGroup {
                tile_texture: true,
                ..group.clone()
            },
        ] {
            mesh.material_groups[1] = bad;
            assert!(mesh.check().is_err());
        }
        mesh.material_groups[1] = group;
        mesh.data.indices[3] = 2;
        assert!(mesh.check().is_err());
        mesh.data.indices[3] = 3;
        mesh.data.uvs = vec![0.; 12];
        mesh.data.layers = vec![0; 6];
        mesh.data.texture_layers = vec!["water".into()];
        mesh.material_groups[0].texture = Some("wood".into());
        mesh.material_groups[1].array = true;
        mesh.check().unwrap();
        mesh.material_groups.pop();
        assert!(mesh.check().is_err());
    }

    #[test]
    fn texture_lighting_is_opt_in() {
        let plain = serde_json::to_value(triangle()).unwrap();
        let mut draw: MeshSubmission = serde_json::from_value(plain.clone()).unwrap();
        assert_eq!(draw.lighting_texels, 0);
        assert_eq!(serde_json::to_value(&draw).unwrap(), plain);
        draw.lighting_texels = 16;
        let saved = serde_json::to_value(&draw).unwrap();
        assert_eq!(
            serde_json::from_value::<MeshSubmission>(saved).unwrap(),
            draw
        );
    }

    fn triangle() -> MeshData {
        MeshData {
            name: "t".into(),
            positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.],
            normals: vec![0., 0., 1., 0., 0., 1., 0., 0., 1.],
            colors: vec![1.; 12],
            indices: vec![0, 1, 2],
            origin: [0.; 3],
            emission: None,
            roughness: 0.9,
            transition_ms: 0,
            collider: false,
            collider_kind: ColliderKind::Trimesh,
            collider_boxes: Vec::new(),
            member: None,
            blend: Default::default(),
            texture_layers: Vec::new(),
            layers: Vec::new(),
            uvs: Vec::new(),
            texture: None,
            gpu: None,
            body: None,
            cull_cell: None,
        }
    }

    #[test]
    fn textured_meshes_carry_uvs_and_a_path() {
        let mut mesh = triangle();
        mesh.uvs = vec![0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
        mesh.texture = Some("assets/textures/grass.png".into());
        assert!(mesh.check().is_ok());
        mesh.uvs.pop();
        assert!(mesh.check().is_err());
    }

    #[test]
    fn texture_arrays_need_a_layer_per_vertex_inside_the_stack() {
        let mut mesh = triangle();
        mesh.uvs = vec![0.0, 0.0, 3.0, 0.0, 0.0, 2.0];
        mesh.texture_layers = vec!["a.png".into(), "b.png".into()];
        mesh.layers = vec![0, 1, 1];
        assert_eq!(mesh.check(), Ok(()));
        mesh.layers[2] = 2;
        assert!(mesh.check().is_err());
        mesh.layers[2] = 0;
        mesh.texture = Some("c.png".into());
        assert!(mesh.check().is_err());
        mesh.texture = None;
        mesh.texture_layers.clear();
        assert!(mesh.check().is_err(), "layers without an array");
    }

    #[test]
    fn a_consistent_mesh_passes() {
        assert_eq!(triangle().check(), Ok(()));
    }

    #[test]
    fn quad_packets_and_visual_transition_limits_are_checked() {
        let mut mesh = triangle();
        mesh.gpu = Some(GpuVertices {
            buffer: "quads".into(),
            vertices: 6,
            quads: Some(CompactQuads {
                records: vec![[0, 1 | 1 << 8]],
                palette: vec![[1.0; 4]],
                voxel: 1.0,
            }),
        });
        assert!(mesh.check().is_ok());
        let mut bad = mesh.clone();
        bad.gpu.as_mut().unwrap().quads.as_mut().unwrap().records[0][0] |= 128 << 8;
        assert!(bad.check().is_err());
        let mut bad = mesh.clone();
        bad.gpu.as_mut().unwrap().quads.as_mut().unwrap().records[0][1] |= 1 << 16;
        assert!(bad.check().is_err());
        mesh.transition_ms = 150;
        assert!(mesh.check().is_ok());
        mesh.collider = true;
        assert!(mesh.check().is_err());
        mesh.collider = false;
        mesh.transition_ms = 501;
        assert!(mesh.check().is_err());
    }

    #[test]
    fn mismatched_arrays_are_named() {
        let mut mesh = triangle();
        mesh.colors.pop();
        assert!(mesh.check().unwrap_err().contains("rgba"));
        let mut mesh = triangle();
        mesh.indices[2] = 3;
        assert!(mesh.check().unwrap_err().contains("past 3"));
        let mut mesh = triangle();
        mesh.positions[1] = f32::NAN;
        assert!(mesh.check().unwrap_err().contains("finite"));
        let mut mesh = triangle();
        mesh.name.clear();
        assert!(mesh.check().is_err());
    }

    #[test]
    fn compute_capacity_and_moving_body_fields_are_checked() {
        let mut mesh = triangle();
        mesh.gpu = Some(GpuVertices {
            buffer: "vertices".into(),
            vertices: 2,
            quads: None,
        });
        assert!(mesh.check().is_err());
        mesh.gpu.as_mut().unwrap().vertices = 3;
        assert!(mesh.check().is_ok());
        mesh.body = Some(MeshBody {
            mass: 1.0,
            velocity: [0.; 3],
            angular_velocity: [0.; 3],
            rotation: [0., 0., 0., 1.],
            kinematic: false,
        });
        assert!(mesh.check().is_err());
        mesh.collider = true;
        mesh.collider_kind = ColliderKind::ConvexHull;
        assert!(mesh.check().is_ok());
        mesh.body.as_mut().unwrap().rotation = [0.; 4];
        assert!(mesh.check().is_err());
        // A kinematic deck may keep its exact trimesh and needs no mass.
        mesh.collider_kind = ColliderKind::Trimesh;
        mesh.body = Some(MeshBody {
            mass: 0.0,
            velocity: [0.; 3],
            angular_velocity: [0.; 3],
            rotation: [0., 0., 0., 1.],
            kinematic: true,
        });
        assert!(mesh.check().is_ok());
        mesh.collider = false;
        assert!(mesh.check().is_err());
    }

    #[test]
    fn mesh_poses_need_a_name_and_a_unit_rotation() {
        let mut pose: MeshPose =
            serde_json::from_value(serde_json::json!({"name":"deck","position":[1,2,3]})).unwrap();
        assert_eq!(pose.rotation, [0., 0., 0., 1.]);
        assert!(pose.check().is_ok());
        pose.rotation = [0., 0., 0., 2.];
        assert!(pose.check().is_err());
        pose.rotation = [0., 0., 0., 1.];
        pose.velocity[0] = f32::NAN;
        assert!(pose.check().is_err());
    }

    #[test]
    fn it_reads_from_json_with_defaults() {
        let mesh: MeshData = serde_json::from_value(serde_json::json!({
            "name": "t",
            "positions": [0, 0, 0, 1, 0, 0, 0, 1, 0],
            "normals": [0, 0, 1, 0, 0, 1, 0, 0, 1],
            "colors": [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
            "indices": [0, 1, 2],
        }))
        .unwrap();
        assert_eq!(mesh.roughness, 0.9);
        assert!(!mesh.collider && mesh.emission.is_none());
        assert_eq!(mesh.check(), Ok(()));
    }
}
