//! Dynamic bounce light (study 031): an irradiance probe that relights
//! itself every few frames instead of waiting for a bake.
//!
//! The scene is a coarse voxel grid of opaque cells, each with an albedo and
//! an emission. Every brick of the probe shoots rays through that grid; a
//! ray that hits a cell brings back the light leaving it (its emission, its
//! direct light behind a shadow ray, and the bounce the grid itself gave it
//! last time, which is how more than one bounce builds up), and a ray that
//! leaves the grid brings back the sky. The rays fold into the brick's
//! ambient cube with a moving average that lets go faster when the light
//! changes a lot, so a door opening shows within a few updates.
//!
//! Units match Bevy's: a light's `intensity` is luminous intensity (lumens
//! over 4 pi for a point light), a cube holds irradiance over pi, and the
//! sky is the radiance a ray that escapes sees. `reference` is a brute
//! force path tracer over the same grid, the oracle the tests hold the
//! probes to.

use crate::probe::{AmbientCube, CUBE_AXES, IrradianceGrid, MAX_GRID};
pub use glam::{Affine3A, Quat, Vec3};
use std::f32::consts::PI;

/// Most cells along one axis of the scene grid; a bigger box gets bigger
/// cells instead.
pub const MAX_CELLS: u32 = 160;

/// Most distinct surfaces one grid tells apart.
const MAX_SURFACES: usize = 255;

/// What a solid cell is made of.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Surface {
    /// Diffuse color, linear.
    pub albedo: [f32; 3],
    /// Light it gives off by itself, as radiance.
    pub emission: [f32; 3],
}

/// The coarse scene the probes trace against: an axis-aligned grid of
/// cells, each empty or one of up to 255 surfaces.
#[derive(Debug, Clone)]
pub struct VoxelScene {
    pub origin: Vec3,
    pub cell: f32,
    pub dims: [u32; 3],
    /// 0 is empty, otherwise one more than an index into `surfaces`.
    cells: Vec<u8>,
    surfaces: Vec<Surface>,
}

/// Where a ray stopped.
#[derive(Debug, Clone, Copy)]
pub struct Hit {
    pub t: f32,
    pub point: Vec3,
    /// The face it came in through, pointing back at the ray.
    pub normal: Vec3,
    pub surface: Surface,
    /// The ray started inside a solid cell.
    pub inside: bool,
}

impl VoxelScene {
    /// An empty grid over `min..max`, cells `cell` metres wide unless that
    /// would take more than `MAX_CELLS` along an axis.
    pub fn new(min: Vec3, max: Vec3, cell: f32) -> VoxelScene {
        let extent = (max - min).max(Vec3::splat(0.01));
        let cell = cell.max(0.01).max(extent.max_element() / MAX_CELLS as f32);
        let dims = (extent / cell)
            .ceil()
            .as_uvec3()
            .max(glam::UVec3::ONE)
            .to_array();
        VoxelScene {
            origin: min,
            cell,
            dims,
            cells: vec![0; (dims[0] * dims[1] * dims[2]) as usize],
            surfaces: Vec::new(),
        }
    }

    pub fn max(&self) -> Vec3 {
        self.origin + glam::UVec3::from_array(self.dims).as_vec3() * self.cell
    }

    /// X-fastest surface IDs for compute. Zero is air, other IDs are one-based.
    pub fn voxels(&self) -> (&[u8], &[Surface]) {
        (&self.cells, &self.surfaces)
    }

    /// Empties every cell, keeping the grid.
    pub fn clear(&mut self) {
        self.cells.fill(0);
        self.surfaces.clear();
    }

    fn surface_id(&mut self, surface: Surface) -> u8 {
        if let Some(at) = self.surfaces.iter().position(|s| *s == surface) {
            return at as u8 + 1;
        }
        if self.surfaces.len() >= MAX_SURFACES {
            // Out of slots: the closest albedo stands in.
            let distance = |s: &Surface| {
                (0..3)
                    .map(|c| (s.albedo[c] - surface.albedo[c]).abs())
                    .sum::<f32>()
            };
            let (at, _) = self
                .surfaces
                .iter()
                .enumerate()
                .min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)))
                .unwrap();
            return at as u8 + 1;
        }
        self.surfaces.push(surface);
        self.surfaces.len() as u8
    }

    fn index(&self, at: [i32; 3]) -> Option<usize> {
        let [nx, ny, nz] = self.dims.map(|n| n as i32);
        if at[0] < 0 || at[1] < 0 || at[2] < 0 || at[0] >= nx || at[1] >= ny || at[2] >= nz {
            return None;
        }
        Some((at[0] + nx * (at[1] + ny * at[2])) as usize)
    }

    fn cell_of(&self, point: Vec3) -> [i32; 3] {
        ((point - self.origin) / self.cell)
            .floor()
            .as_ivec3()
            .to_array()
    }

    /// The surface at `point`, if its cell is solid.
    pub fn surface_at(&self, point: Vec3) -> Option<Surface> {
        let id = self.cells[self.index(self.cell_of(point))?];
        (id > 0).then(|| self.surfaces[id as usize - 1])
    }

    /// Fills every cell whose centre lies in a turned box. A side thinner
    /// than a cell still fills one layer, so floors and panels stay solid.
    pub fn fill_box(&mut self, center: Vec3, rotation: Quat, half: Vec3, surface: Surface) {
        let half = half.abs();
        let reach = half.max(Vec3::splat(self.cell * 0.5));
        let inverse = rotation.inverse();
        let corner = (rotation * Vec3::X * reach.x).abs()
            + (rotation * Vec3::Y * reach.y).abs()
            + (rotation * Vec3::Z * reach.z).abs();
        let lo = self.cell_of(center - corner);
        let hi = self.cell_of(center + corner);
        let id = self.surface_id(surface);
        let inside = reach + Vec3::splat(1e-4);
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let Some(at) = self.index([x, y, z]) else {
                        continue;
                    };
                    let centre =
                        self.origin + (Vec3::new(x as f32, y as f32, z as f32) + 0.5) * self.cell;
                    let local = (inverse * (centre - center)).abs();
                    if local.cmple(inside).all() {
                        self.cells[at] = id;
                    }
                }
            }
        }
    }

    /// Fills every cell a mesh's triangles pass through, so a hollow room
    /// stays hollow. `transform` takes the triangles into the world.
    pub fn fill_mesh(&mut self, triangles: &[[Vec3; 3]], transform: Affine3A, surface: Surface) {
        let id = self.surface_id(surface);
        let (lo, hi) = (self.origin, self.max());
        for triangle in triangles {
            let world = triangle.map(|p| transform.transform_point3(p));
            let min = world[0].min(world[1]).min(world[2]);
            let max = world[0].max(world[1]).max(world[2]);
            if min.cmpgt(hi).any() || max.cmplt(lo).any() {
                continue;
            }
            self.fill_triangle(world, id);
        }
    }

    fn fill_triangle(&mut self, triangle: [Vec3; 3], id: u8) {
        let min = triangle[0].min(triangle[1]).min(triangle[2]);
        let max = triangle[0].max(triangle[1]).max(triangle[2]);
        let top = self.dims.map(|n| n as i32 - 1);
        let lo = self.cell_of(min);
        let hi = self.cell_of(max);
        let half = self.cell * 0.5;
        for z in lo[2].max(0)..=hi[2].min(top[2]) {
            for y in lo[1].max(0)..=hi[1].min(top[1]) {
                for x in lo[0].max(0)..=hi[0].min(top[0]) {
                    let centre =
                        self.origin + (Vec3::new(x as f32, y as f32, z as f32) + 0.5) * self.cell;
                    if triangle_meets_cube(triangle, centre, half)
                        && let Some(at) = self.index([x, y, z])
                    {
                        self.cells[at] = id;
                    }
                }
            }
        }
    }

    /// A cheap fingerprint of which cells are what, to notice the scene
    /// changing.
    pub fn fingerprint(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |byte: u8| {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        };
        for id in &self.cells {
            eat(*id);
        }
        for s in &self.surfaces {
            for v in s.albedo.iter().chain(&s.emission) {
                for b in v.to_le_bytes() {
                    eat(b);
                }
            }
        }
        hash
    }

    /// Steps a ray cell by cell (Amanatides and Woo) until it meets a solid
    /// cell, leaves the grid or passes `max_t`.
    pub fn trace(&self, from: Vec3, dir: Vec3, max_t: f32) -> Option<Hit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO {
            return None;
        }
        let lo = self.origin;
        let hi = self.max();
        // Clip to the grid; `t0` is where the ray first is inside it.
        let inv = dir.recip();
        let a = (lo - from) * inv;
        let b = (hi - from) * inv;
        let near = a.min(b);
        let far = a.max(b);
        let t_enter = near.max_element().max(0.0);
        let t_exit = far.min_element().min(max_t);
        if t_enter > t_exit {
            return None;
        }
        let start = from + dir * t_enter;
        let mut cell = self.cell_of(start);
        for axis in 0..3 {
            cell[axis] = cell[axis].clamp(0, self.dims[axis] as i32 - 1);
        }
        let mut entered = if t_enter > 0.0 {
            // The face it came in through.
            let axis = if near.x >= near.y && near.x >= near.z {
                0
            } else if near.y >= near.z {
                1
            } else {
                2
            };
            Some(axis)
        } else {
            None
        };
        let step: [i32; 3] = std::array::from_fn(|i| if dir[i] > 0.0 { 1 } else { -1 });
        let mut t_max = [0.0f32; 3];
        let mut t_delta = [0.0f32; 3];
        for i in 0..3 {
            if dir[i] == 0.0 {
                t_max[i] = f32::INFINITY;
                t_delta[i] = f32::INFINITY;
                continue;
            }
            let boundary =
                self.origin[i] + (cell[i] + if step[i] > 0 { 1 } else { 0 }) as f32 * self.cell;
            t_max[i] = (boundary - from[i]) / dir[i];
            t_delta[i] = self.cell / dir[i].abs();
        }
        let mut t = t_enter;
        let mut first = true;
        loop {
            let id = self.cells[self.index(cell)?];
            if id > 0 {
                let surface = self.surfaces[id as usize - 1];
                let inside = first && entered.is_none();
                let normal = match entered {
                    Some(axis) => {
                        let mut n = Vec3::ZERO;
                        n[axis] = -step[axis] as f32;
                        n
                    }
                    None => -dir,
                };
                return Some(Hit {
                    t,
                    point: from + dir * t,
                    normal,
                    surface,
                    inside,
                });
            }
            first = false;
            let axis = if t_max[0] < t_max[1] && t_max[0] < t_max[2] {
                0
            } else if t_max[1] < t_max[2] {
                1
            } else {
                2
            };
            t = t_max[axis];
            if t > t_exit {
                return None;
            }
            cell[axis] += step[axis];
            t_max[axis] += t_delta[axis];
            entered = Some(axis);
        }
    }

    /// Whether nothing solid lies between two points.
    pub fn clear_between(&self, from: Vec3, to: Vec3) -> bool {
        let span = to - from;
        let length = span.length();
        if length <= 1e-5 {
            return true;
        }
        self.trace(from, span / length, length).is_none()
    }
}

/// Whether a triangle touches a cube, by separating axes (Akenine-Moller):
/// the cube's faces, the triangle's plane and the nine edge crossings.
fn triangle_meets_cube(triangle: [Vec3; 3], centre: Vec3, half: f32) -> bool {
    let v = triangle.map(|p| p - centre);
    let h = Vec3::splat(half * (1.0 + 1e-4));
    let outside = |axis: Vec3| {
        let p = [axis.dot(v[0]), axis.dot(v[1]), axis.dot(v[2])];
        let r = h.dot(axis.abs());
        p[0].min(p[1]).min(p[2]) > r || p[0].max(p[1]).max(p[2]) < -r
    };
    let edges = [v[1] - v[0], v[2] - v[1], v[0] - v[2]];
    if [Vec3::X, Vec3::Y, Vec3::Z].into_iter().any(outside) {
        return false;
    }
    if outside(edges[0].cross(edges[1])) {
        return false;
    }
    !edges.iter().any(|edge| {
        [Vec3::X, Vec3::Y, Vec3::Z].into_iter().any(|axis| {
            let cross = axis.cross(*edge);
            cross.length_squared() > 1e-12 && outside(cross)
        })
    })
}

/// A light the probes see, in Bevy's units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BounceLight {
    /// `intensity` is luminous intensity per channel (color times lumens
    /// over 4 pi); light fades to nothing at `range`.
    Point {
        position: Vec3,
        intensity: [f32; 3],
        range: f32,
    },
    /// A point light inside a cone along `direction`, fading between the
    /// inner and outer half angles (radians).
    Spot {
        position: Vec3,
        direction: Vec3,
        intensity: [f32; 3],
        range: f32,
        inner: f32,
        outer: f32,
    },
    /// Light travelling along `direction`; `illuminance` in lux per channel.
    Directional {
        direction: Vec3,
        illuminance: [f32; 3],
    },
}

/// Bevy's point light falloff: inverse square, smoothly cut to zero at the
/// range.
fn distance_attenuation(distance_squared: f32, range: f32) -> f32 {
    let inverse_range_squared = 1.0 / (range * range).max(1e-8);
    let factor = distance_squared * inverse_range_squared;
    let smooth = (1.0 - factor * factor).clamp(0.0, 1.0);
    smooth * smooth / distance_squared.max(1e-4)
}

/// Bevy's spot cone: a squared linear ramp between the cosines.
fn spot_attenuation(cos_angle: f32, inner: f32, outer: f32) -> f32 {
    let (cos_outer, cos_inner) = (outer.cos(), inner.min(outer).cos());
    let scale = 1.0 / (cos_inner - cos_outer).max(1e-4);
    let offset = -cos_outer * scale;
    let a = (cos_angle * scale + offset).clamp(0.0, 1.0);
    a * a
}

/// How far a shadow ray starts off the surface, in cells: enough to leave
/// the solid cell it sits on.
pub const SURFACE_OFFSET: f32 = 0.05;

/// The direct irradiance arriving at a surface point from every light,
/// behind shadow rays through the grid.
pub fn direct_irradiance(
    scene: &VoxelScene,
    lights: &[BounceLight],
    point: Vec3,
    normal: Vec3,
) -> [f32; 3] {
    let from = point + normal * (scene.cell * SURFACE_OFFSET);
    let mut sum = [0.0f32; 3];
    for light in lights {
        let (toward, scale, distance) = match *light {
            BounceLight::Point {
                position,
                intensity,
                range,
            } => {
                let span = position - from;
                let d2 = span.length_squared();
                let a = distance_attenuation(d2, range);
                (
                    span.normalize_or_zero(),
                    intensity.map(|c| c * a),
                    d2.sqrt(),
                )
            }
            BounceLight::Spot {
                position,
                direction,
                intensity,
                range,
                inner,
                outer,
            } => {
                let span = position - from;
                let d2 = span.length_squared();
                let toward = span.normalize_or_zero();
                let cone =
                    spot_attenuation((-toward).dot(direction.normalize_or_zero()), inner, outer);
                let a = distance_attenuation(d2, range) * cone;
                (toward, intensity.map(|c| c * a), d2.sqrt())
            }
            BounceLight::Directional {
                direction,
                illuminance,
            } => (-direction.normalize_or_zero(), illuminance, f32::INFINITY),
        };
        let cos = normal.dot(toward);
        if cos <= 0.0 || scale.iter().all(|c| *c <= 0.0) {
            continue;
        }
        let max_t = if distance.is_finite() {
            distance
        } else {
            (scene.max() - scene.origin).length() * 2.0
        };
        if scene.trace(from, toward, max_t).is_some() {
            continue;
        }
        for c in 0..3 {
            sum[c] += scale[c] * cos;
        }
    }
    sum
}

/// How hard a volume works.
#[derive(Debug, Clone, PartialEq)]
pub struct BounceSettings {
    /// Rays per brick per update.
    pub rays: u32,
    /// The most of the old value an update keeps, 0..1, once the light
    /// has been still a while. After a change it averages up to this.
    pub hysteresis: f32,
    /// Radiance a ray that escapes the grid sees.
    pub sky: SkyMap,
}

impl Default for BounceSettings {
    fn default() -> Self {
        BounceSettings {
            rays: 128,
            hysteresis: 0.95,
            sky: SkyMap::black(),
        }
    }
}

/// An irradiance probe's grid of bricks that relights itself.
#[derive(Debug, Clone)]
pub struct BounceVolume {
    pub center: Vec3,
    pub rotation: Quat,
    pub half: Vec3,
    pub bricks: [u32; 3],
    cubes: Vec<AmbientCube>,
    /// The brick has had at least one update.
    primed: Vec<bool>,
    /// The brick sits in a solid cell; it borrows its neighbours' light.
    buried: Vec<bool>,
    /// The next brick an update starts at.
    next: usize,
    /// Updates so far, which turns each update's rays a different way.
    pass: u32,
    /// What the scene and lights looked like at the last `notice`.
    key: Option<u64>,
    /// Updates each brick still takes without keeping any old light,
    /// because the scene changed under it.
    fresh: Vec<u8>,
    /// Updates each brick has averaged since its last reset, which ramps
    /// its smoothing back up as a running mean.
    count: Vec<u16>,
}

/// Updates a brick takes without history after the scene changes: the
/// first sees the new geometry, the next lets stale bounce in the feedback
/// die down.
const SETTLE_UPDATES: u8 = 3;

/// Rays that start inside geometry see nothing; DDGI does the same with
/// back faces.
const BURIED: AmbientCube = [[0.0; 3]; 6];

impl BounceVolume {
    pub fn new(center: Vec3, rotation: Quat, half: Vec3, bricks: [u32; 3]) -> BounceVolume {
        let bricks = bricks.map(|n| n.clamp(1, MAX_GRID));
        let count = (bricks[0] * bricks[1] * bricks[2]) as usize;
        BounceVolume {
            center,
            rotation,
            half: half.abs().max(Vec3::splat(0.005)),
            bricks,
            cubes: vec![BURIED; count],
            primed: vec![false; count],
            buried: vec![false; count],
            next: 0,
            pass: 0,
            key: None,
            fresh: vec![0; count],
            count: vec![0; count],
        }
    }

    /// Tells the volume what the scene looks like now (`scene_key`). When
    /// that changed, every brick drops its history for its next few
    /// updates, so a moved wall or light shows at once rather than fading
    /// in; a still scene keeps its smoothing.
    pub fn notice(&mut self, key: u64) {
        if self.key.is_some_and(|old| old != key) {
            self.fresh.fill(SETTLE_UPDATES);
        }
        self.key = Some(key);
    }

    pub fn len(&self) -> usize {
        self.cubes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cubes.is_empty()
    }

    /// Moves the box without dropping the light it has gathered, unless the
    /// grid itself changed shape.
    pub fn place(&mut self, center: Vec3, rotation: Quat, half: Vec3, bricks: [u32; 3]) {
        let bricks = bricks.map(|n| n.clamp(1, MAX_GRID));
        if bricks != self.bricks {
            *self = BounceVolume::new(center, rotation, half, bricks);
            return;
        }
        self.center = center;
        self.rotation = rotation;
        self.half = half.abs().max(Vec3::splat(0.005));
    }

    fn coords(&self, index: usize) -> [u32; 3] {
        let [nx, ny, _] = self.bricks;
        let i = index as u32;
        [i % nx, (i / nx) % ny, i / (nx * ny)]
    }

    /// Where brick `index` samples, in the world.
    pub fn brick_point(&self, index: usize) -> Vec3 {
        let [x, y, z] = self.coords(index);
        let at = |i: u32, n: u32| (i as f32 + 0.5) / n as f32 - 0.5;
        let local = Vec3::new(
            at(x, self.bricks[0]),
            at(y, self.bricks[1]),
            at(z, self.bricks[2]),
        ) * self.half
            * 2.0;
        self.center + self.rotation * local
    }

    /// Whether every brick has been updated at least once.
    pub fn primed(&self) -> bool {
        self.primed.iter().all(|p| *p)
    }

    /// Read-only inputs for one pass. Buried bricks have no ray origin.
    pub fn batch(
        &self,
        scene: &VoxelScene,
        rays: u32,
        budget: usize,
    ) -> (Vec<Option<Vec3>>, Vec<Vec3>) {
        let origins = (0..budget.min(self.len()))
            .map(|offset| {
                let point = self.brick_point((self.next + offset) % self.len());
                scene.surface_at(point).is_none().then_some(point)
            })
            .collect();
        (origins, ray_directions(rays.max(6), self.pass))
    }

    /// Light for feedback, in the same order as the irradiance grid.
    pub fn cubes(&self) -> &[AmbientCube] {
        &self.cubes
    }

    /// Updates up to `budget` bricks, carrying on from where the last
    /// update stopped. Returns how many rays it traced.
    pub fn update(
        &mut self,
        scene: &VoxelScene,
        lights: &[BounceLight],
        settings: &BounceSettings,
        budget: usize,
    ) -> usize {
        let (origins, directions) = self.batch(scene, settings.rays, budget);
        let mut traced = 0;
        let mut results = Vec::with_capacity(origins.len());
        for origin in origins {
            let Some(origin) = origin else {
                results.push(None);
                continue;
            };
            let mut sums = [[0.0f32; 3]; 6];
            let mut weights = [0.0f32; 6];
            for dir in &directions {
                let radiance = ray_radiance(scene, lights, settings, self, origin, *dir);
                traced += 1;
                for (axis, normal) in CUBE_AXES.iter().enumerate() {
                    let cos = dir.dot(Vec3::from_array(*normal));
                    if cos <= 0.0 {
                        continue;
                    }
                    for c in 0..3 {
                        sums[axis][c] += radiance[c] * cos;
                    }
                    weights[axis] += cos;
                }
            }
            let fresh: AmbientCube =
                std::array::from_fn(|axis| sums[axis].map(|s| s / weights[axis].max(1e-6)));
            results.push(Some(fresh));
        }
        self.apply_batch(results, settings.hysteresis);
        traced
    }

    /// Commit in batch order after all rays have sampled the previous grid.
    pub fn apply_batch(
        &mut self,
        results: impl IntoIterator<Item = Option<AmbientCube>>,
        hysteresis: f32,
    ) {
        for fresh in results {
            let index = self.next;
            self.next = (self.next + 1) % self.len();
            if self.next == 0 {
                self.pass = self.pass.wrapping_add(1);
            }
            self.buried[index] = fresh.is_none();
            let Some(fresh) = fresh else {
                self.primed[index] = true;
                continue;
            };
            if !self.primed[index] {
                self.cubes[index] = fresh;
                self.primed[index] = true;
                self.count[index] = 1;
                continue;
            }
            // Only `notice` resets a brick: judging change from the rays
            // themselves mistakes noise for news, and a still room flickers.
            let old = self.cubes[index];
            if self.fresh[index] > 0 {
                self.fresh[index] -= 1;
                self.count[index] = 0;
            }
            // A running mean since the last reset, until it would keep more
            // than the hysteresis allows.
            let n = self.count[index] as f32;
            let keep = (n / (n + 1.0)).min(hysteresis.clamp(0.0, 0.99));
            self.count[index] = self.count[index].saturating_add(1);
            self.cubes[index] = std::array::from_fn(|axis| {
                std::array::from_fn(|c| old[axis][c] * keep + fresh[axis][c] * (1.0 - keep))
            });
        }
        self.fill_buried();
    }

    /// Updates every brick once.
    pub fn update_all(
        &mut self,
        scene: &VoxelScene,
        lights: &[BounceLight],
        settings: &BounceSettings,
    ) -> usize {
        let count = self.len();
        self.update(scene, lights, settings, count)
    }

    /// A buried brick takes the mean of its open neighbours, so trilinear
    /// sampling near a wall doesn't pull in black.
    fn fill_buried(&mut self) {
        let [nx, ny, nz] = self.bricks.map(|n| n as i32);
        for index in 0..self.cubes.len() {
            if !self.buried[index] {
                continue;
            }
            let [x, y, z] = self.coords(index).map(|n| n as i32);
            let mut sum = [[0.0f32; 3]; 6];
            let mut n = 0;
            for (dx, dy, dz) in [
                (1, 0, 0),
                (-1, 0, 0),
                (0, 1, 0),
                (0, -1, 0),
                (0, 0, 1),
                (0, 0, -1),
            ] {
                let (ax, ay, az) = (x + dx, y + dy, z + dz);
                if ax < 0 || ay < 0 || az < 0 || ax >= nx || ay >= ny || az >= nz {
                    continue;
                }
                let at = (ax + nx * (ay + ny * az)) as usize;
                if self.buried[at] || !self.primed[at] {
                    continue;
                }
                for (axis, rgb) in self.cubes[at].iter().enumerate() {
                    for c in 0..3 {
                        sum[axis][c] += rgb[c];
                    }
                }
                n += 1;
            }
            self.cubes[index] = if n == 0 {
                BURIED
            } else {
                sum.map(|rgb| rgb.map(|v| v / n as f32))
            };
        }
    }

    /// The grid as Bevy's irradiance volume takes it.
    pub fn grid(&self) -> IrradianceGrid {
        IrradianceGrid {
            bricks: self.bricks,
            cubes: self.cubes.clone(),
        }
    }

    /// What a surface at `point` facing `normal` gets back from the
    /// volume, the way Bevy samples it: trilinear between bricks, clamped
    /// at the outer ones, then the ambient cube weighted by the squared
    /// normal. Irradiance over pi; zero outside the box.
    pub fn sample(&self, point: Vec3, normal: Vec3) -> [f32; 3] {
        let local = self.rotation.inverse() * (point - self.center) / (self.half * 2.0);
        if local.abs().max_element() > 0.5 + 1e-4 {
            return [0.0; 3];
        }
        let n = self.rotation.inverse() * normal.normalize_or_zero();
        let uvw = local + 0.5;
        let mut base = [0usize; 3];
        let mut frac = [0.0f32; 3];
        for axis in 0..3 {
            let count = self.bricks[axis];
            let t = (uvw[axis] * count as f32 - 0.5).clamp(0.0, (count - 1) as f32);
            base[axis] = (t.floor() as usize).min(count as usize - 1);
            frac[axis] = t - base[axis] as f32;
        }
        let mut out = [0.0f32; 3];
        for corner in 0..8usize {
            let mut weight = 1.0;
            let mut at = [0u32; 3];
            for axis in 0..3 {
                let high = corner >> axis & 1 == 1;
                let i = base[axis] + high as usize;
                if i >= self.bricks[axis] as usize {
                    weight = 0.0;
                    break;
                }
                weight *= if high { frac[axis] } else { 1.0 - frac[axis] };
                at[axis] = i as u32;
            }
            if weight == 0.0 {
                continue;
            }
            let [nx, ny, _] = self.bricks;
            let cube = &self.cubes[(at[0] + nx * (at[1] + ny * at[2])) as usize];
            let value = cube_lookup(cube, n);
            for c in 0..3 {
                out[c] += value[c] * weight;
            }
        }
        out
    }
}

/// A fingerprint of everything a volume's light depends on: the grid, the
/// lights and the sky. Feed it to `BounceVolume::notice`.
pub fn scene_key(scene: &VoxelScene, lights: &[BounceLight], sky: &SkyMap) -> u64 {
    let mut hash = scene.fingerprint();
    let mut eat = |v: f32| {
        hash ^= v.to_bits() as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    };
    for light in lights {
        let parts: Vec<f32> = match *light {
            BounceLight::Point {
                position,
                intensity,
                range,
            } => [position.to_array().as_slice(), &intensity, &[range]].concat(),
            BounceLight::Spot {
                position,
                direction,
                intensity,
                range,
                inner,
                outer,
            } => [
                position.to_array().as_slice(),
                &direction.to_array(),
                &intensity,
                &[range, inner, outer],
            ]
            .concat(),
            BounceLight::Directional {
                direction,
                illuminance,
            } => [direction.to_array().as_slice(), &illuminance].concat(),
        };
        parts.into_iter().for_each(&mut eat);
    }
    sky.texels().iter().flatten().copied().for_each(&mut eat);
    hash
}

/// What a ray that leaves the grid sees: a small cube map of radiance,
/// `size` texels a side, faces in the standard order (+X, -X, +Y, -Y, +Z,
/// -Z) with the standard face mapping, read nearest. Eight a side keeps a
/// sky's horizon where it is, which a single ambient cube can't: its sides
/// would leak half the zenith into the ground.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyMap {
    size: u32,
    texels: std::sync::Arc<Vec<[f32; 3]>>,
}

impl SkyMap {
    /// No sky: escaped rays bring back nothing.
    pub fn black() -> SkyMap {
        SkyMap::uniform([0.0; 3])
    }

    /// The same radiance every way.
    pub fn uniform(rgb: [f32; 3]) -> SkyMap {
        SkyMap::from_texels(1, vec![rgb; 6])
    }

    /// Texels laid out face by face, row by row. A wrong length is black.
    pub fn from_texels(size: u32, texels: Vec<[f32; 3]>) -> SkyMap {
        let size = size.max(1);
        if texels.len() != (6 * size * size) as usize {
            return SkyMap::uniform([0.0; 3]);
        }
        SkyMap {
            size,
            texels: std::sync::Arc::new(texels),
        }
    }

    /// Each texel is `radiance` along its centre's direction.
    pub fn from_fn(size: u32, radiance: impl Fn(Vec3) -> [f32; 3]) -> SkyMap {
        let size = size.max(1);
        let texels = (0..6)
            .flat_map(|face| (0..size).flat_map(move |j| (0..size).map(move |i| (face, i, j))))
            .map(|(face, i, j)| radiance(SkyMap::texel_direction(face, i, j, size)))
            .collect();
        SkyMap::from_texels(size, texels)
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    pub fn texels(&self) -> &[[f32; 3]] {
        &self.texels
    }

    /// The direction through texel `i`, `j` of `face`'s centre, unit
    /// length.
    pub fn texel_direction(face: u32, i: u32, j: u32, size: u32) -> Vec3 {
        let s = 2.0 * (i as f32 + 0.5) / size as f32 - 1.0;
        let t = 2.0 * (j as f32 + 0.5) / size as f32 - 1.0;
        match face {
            0 => Vec3::new(1.0, -t, -s),
            1 => Vec3::new(-1.0, -t, s),
            2 => Vec3::new(s, 1.0, t),
            3 => Vec3::new(s, -1.0, -t),
            4 => Vec3::new(s, -t, 1.0),
            _ => Vec3::new(-s, -t, -1.0),
        }
        .normalize()
    }

    /// The radiance along `dir`.
    pub fn lookup(&self, dir: Vec3) -> [f32; 3] {
        let a = dir.abs();
        let (face, s, t, major) = if a.x >= a.y && a.x >= a.z {
            if dir.x >= 0.0 {
                (0, -dir.z, -dir.y, a.x)
            } else {
                (1, dir.z, -dir.y, a.x)
            }
        } else if a.y >= a.z {
            if dir.y >= 0.0 {
                (2, dir.x, dir.z, a.y)
            } else {
                (3, dir.x, -dir.z, a.y)
            }
        } else if dir.z >= 0.0 {
            (4, dir.x, -dir.y, a.z)
        } else {
            (5, -dir.x, -dir.y, a.z)
        };
        if major <= 0.0 {
            return [0.0; 3];
        }
        let texel = |v: f32| {
            let at = ((v / major + 1.0) * 0.5 * self.size as f32).floor() as i64;
            at.clamp(0, self.size as i64 - 1) as usize
        };
        let n = self.size as usize;
        self.texels[face * n * n + texel(t) * n + texel(s)]
    }
}

/// An ambient cube read in one direction, as Bevy's shader does.
pub fn cube_lookup(cube: &AmbientCube, n: Vec3) -> [f32; 3] {
    let n2 = n * n;
    let x = &cube[if n.x >= 0.0 { 0 } else { 1 }];
    let y = &cube[if n.y >= 0.0 { 2 } else { 3 }];
    let z = &cube[if n.z >= 0.0 { 4 } else { 5 }];
    std::array::from_fn(|c| n2.x * x[c] + n2.y * y[c] + n2.z * z[c])
}

/// The light coming back along one probe ray.
fn ray_radiance(
    scene: &VoxelScene,
    lights: &[BounceLight],
    settings: &BounceSettings,
    previous: &BounceVolume,
    origin: Vec3,
    dir: Vec3,
) -> [f32; 3] {
    let far = (scene.max() - scene.origin).length() * 2.0;
    match scene.trace(origin, dir, far) {
        None => settings.sky.lookup(dir),
        Some(hit) if hit.inside => [0.0; 3],
        Some(hit) => surface_radiance(scene, lights, &hit, |point, normal| {
            let bounce = previous.sample(point, normal);
            bounce.map(|v| v * PI)
        }),
    }
}

/// Light leaving a hit diffuse surface: its emission, plus its albedo over
/// pi times the irradiance reaching it (direct, plus `indirect`'s guess).
fn surface_radiance(
    scene: &VoxelScene,
    lights: &[BounceLight],
    hit: &Hit,
    indirect: impl Fn(Vec3, Vec3) -> [f32; 3],
) -> [f32; 3] {
    let direct = direct_irradiance(scene, lights, hit.point, hit.normal);
    let bounce = indirect(
        hit.point + hit.normal * (scene.cell * SURFACE_OFFSET),
        hit.normal,
    );
    let s = hit.surface;
    std::array::from_fn(|c| s.emission[c] + s.albedo[c] / PI * (direct[c] + bounce[c]))
}

/// `count` directions spread evenly over the sphere (a spherical Fibonacci
/// lattice), turned a different way for each `pass` so successive updates
/// don't keep missing the same gaps.
pub fn ray_directions(count: u32, pass: u32) -> Vec<Vec3> {
    let golden = PI * (3.0 - 5.0f32.sqrt());
    let mut rng = Rng::new(pass as u64 ^ 0x9e37_79b9_7f4a_7c15);
    let turn = Quat::from_axis_angle(rng.unit_vector(), rng.next_f32() * 2.0 * PI);
    (0..count)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f32 + 0.5) / count as f32;
            let r = (1.0 - y * y).max(0.0).sqrt();
            let phi = golden * i as f32;
            turn * Vec3::new(r * phi.cos(), y, r * phi.sin())
        })
        .collect()
}

/// A small deterministic generator (splitmix64), so updates and tests
/// repeat exactly.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in 0..1.
    pub fn next_f32(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn unit_vector(&mut self) -> Vec3 {
        let y = 1.0 - 2.0 * self.next_f32();
        let r = (1.0 - y * y).max(0.0).sqrt();
        let phi = 2.0 * PI * self.next_f32();
        Vec3::new(r * phi.cos(), y, r * phi.sin())
    }

    /// Cosine-weighted around `normal`.
    pub fn cosine_direction(&mut self, normal: Vec3) -> Vec3 {
        let (u, v) = (self.next_f32(), self.next_f32());
        let r = u.sqrt();
        let phi = 2.0 * PI * v;
        let local = Vec3::new(r * phi.cos(), r * phi.sin(), (1.0 - u).max(0.0).sqrt());
        let (t, b) = normal.any_orthonormal_pair();
        (t * local.x + b * local.y + normal * local.z).normalize_or_zero()
    }
}

/// The oracle: indirect irradiance over pi at a surface point, by brute
/// force path tracing over the same grid, `bounces` deep. Direct light at
/// the point itself is left out, as it is from a probe.
#[allow(clippy::too_many_arguments)]
pub fn reference(
    scene: &VoxelScene,
    lights: &[BounceLight],
    sky: &SkyMap,
    point: Vec3,
    normal: Vec3,
    samples: u32,
    bounces: u32,
    seed: u64,
) -> [f32; 3] {
    let mut rng = Rng::new(seed);
    let from = point + normal * (scene.cell * SURFACE_OFFSET);
    let mut sum = [0.0f64; 3];
    for _ in 0..samples {
        let dir = rng.cosine_direction(normal);
        let l = path_radiance(scene, lights, sky, from, dir, bounces, &mut rng);
        for c in 0..3 {
            sum[c] += l[c] as f64;
        }
    }
    sum.map(|s| (s / samples.max(1) as f64) as f32)
}

fn path_radiance(
    scene: &VoxelScene,
    lights: &[BounceLight],
    sky: &SkyMap,
    from: Vec3,
    dir: Vec3,
    bounces: u32,
    rng: &mut Rng,
) -> [f32; 3] {
    let far = (scene.max() - scene.origin).length() * 2.0;
    let Some(hit) = scene.trace(from, dir, far) else {
        return sky.lookup(dir);
    };
    if hit.inside {
        return [0.0; 3];
    }
    let next = if bounces > 1 {
        let start = hit.point + hit.normal * (scene.cell * SURFACE_OFFSET);
        let dir = rng.cosine_direction(hit.normal);
        Some(path_radiance(
            scene,
            lights,
            sky,
            start,
            dir,
            bounces - 1,
            rng,
        ))
    } else {
        None
    };
    // One cosine sample of what reaches the hit: its mean is irradiance
    // over pi, so it goes back in times pi.
    surface_radiance(scene, lights, &hit, |_, _| {
        next.map_or([0.0; 3], |l| l.map(|v| v * PI))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: Surface = Surface {
        albedo: [0.6; 3],
        emission: [0.0; 3],
    };

    #[test]
    fn a_mesh_fills_only_the_cells_its_triangles_cross() {
        let mut scene = VoxelScene::new(Vec3::splat(-2.0), Vec3::splat(2.0), 0.25);
        // A 2 m square floor at y = 0.5 and one tilted triangle above it.
        let quad = [
            [
                Vec3::new(-1.0, 0.0, -1.0),
                Vec3::new(1.0, 0.0, -1.0),
                Vec3::new(1.0, 0.0, 1.0),
            ],
            [
                Vec3::new(-1.0, 0.0, -1.0),
                Vec3::new(1.0, 0.0, 1.0),
                Vec3::new(-1.0, 0.0, 1.0),
            ],
        ];
        let lift = Affine3A::from_translation(Vec3::new(0.0, 0.5, 0.0));
        scene.fill_mesh(&quad, lift, GREY);
        let hit = scene
            .trace(Vec3::new(0.3, 1.8, 0.2), Vec3::NEG_Y, 4.0)
            .unwrap();
        assert!((hit.point.y - 0.75).abs() < 1e-3 && hit.normal == Vec3::Y);
        // Hollow beside it: a ray along the floor's side passes.
        assert!(scene.clear_between(Vec3::new(1.4, 0.6, -1.5), Vec3::new(1.4, 0.6, 1.5)));
        let tilted = [[
            Vec3::new(-1.5, 1.0, 0.0),
            Vec3::new(1.5, 1.6, 0.0),
            Vec3::new(0.0, 1.6, 1.5),
        ]];
        scene.fill_mesh(&tilted, Affine3A::IDENTITY, GREY);
        assert!(!scene.clear_between(Vec3::new(0.0, 1.9, 0.5), Vec3::new(0.0, 1.0, 0.5)));
        // Triangles wholly outside the grid leave it alone.
        let mut empty = VoxelScene::new(Vec3::ZERO, Vec3::ONE, 0.25);
        empty.fill_mesh(&quad, Affine3A::from_translation(Vec3::splat(5.0)), GREY);
        let mut centres =
            (0..64).map(|i| Vec3::new((i % 4) as f32, (i / 4 % 4) as f32, (i / 16) as f32));
        assert!(centres.all(|c| empty.surface_at((c + 0.5) * 0.25).is_none()));
    }

    #[test]
    fn a_ray_stops_at_the_first_solid_cell_with_its_face_normal() {
        let mut scene = VoxelScene::new(Vec3::ZERO, Vec3::splat(4.0), 0.5);
        scene.fill_box(
            Vec3::new(3.0, 2.0, 2.0),
            Quat::IDENTITY,
            Vec3::new(0.25, 2.0, 2.0),
            GREY,
        );
        let hit = scene
            .trace(Vec3::new(0.25, 2.1, 2.1), Vec3::X, 10.0)
            .unwrap();
        assert!((hit.point.x - 2.5).abs() < 1e-4, "{hit:?}");
        assert_eq!(hit.normal, -Vec3::X);
        assert!(!hit.inside);
        // From outside the grid it enters through the near face first.
        assert!(
            scene
                .trace(Vec3::new(-5.0, 2.1, 2.1), -Vec3::X, 100.0)
                .is_none()
        );
        let back = scene
            .trace(Vec3::new(9.0, 2.1, 2.1), -Vec3::X, 100.0)
            .unwrap();
        assert!((back.point.x - 3.5).abs() < 1e-4, "{back:?}");
        assert_eq!(back.normal, Vec3::X);
        // Inside geometry it says so.
        assert!(
            scene
                .trace(Vec3::new(3.0, 2.0, 2.0), Vec3::Y, 10.0)
                .unwrap()
                .inside
        );
    }

    #[test]
    fn a_thin_box_still_fills_one_layer() {
        let mut scene = VoxelScene::new(Vec3::splat(-2.0), Vec3::splat(2.0), 0.25);
        scene.fill_box(Vec3::ZERO, Quat::IDENTITY, Vec3::new(2.0, 0.0, 2.0), GREY);
        assert!(scene.surface_at(Vec3::new(0.3, 0.01, -0.7)).is_some());
        assert!(scene.surface_at(Vec3::new(0.3, 0.3, -0.7)).is_none());
        assert!(!scene.clear_between(Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, -1.0, 0.0)));
    }

    #[test]
    fn direct_light_follows_bevys_inverse_square_and_is_shadowed() {
        let mut scene = VoxelScene::new(Vec3::splat(-8.0), Vec3::splat(8.0), 0.25);
        let light = BounceLight::Point {
            position: Vec3::new(0.0, 2.0, 0.0),
            intensity: [100.0; 3],
            range: 1000.0,
        };
        let e = direct_irradiance(&scene, &[light], Vec3::ZERO, Vec3::Y);
        let offset = 0.25 * SURFACE_OFFSET;
        let expected = 100.0 / (2.0 - offset).powi(2);
        assert!((e[0] - expected).abs() / expected < 1e-3, "{e:?}");
        scene.fill_box(
            Vec3::new(0.0, 1.0, 0.0),
            Quat::IDENTITY,
            Vec3::splat(0.5),
            GREY,
        );
        assert_eq!(
            direct_irradiance(&scene, &[light], Vec3::ZERO, Vec3::Y),
            [0.0; 3]
        );
        // Facing away gets nothing.
        assert_eq!(
            direct_irradiance(&scene, &[light], Vec3::new(4.0, 0.0, 0.0), -Vec3::Y),
            [0.0; 3]
        );
    }

    #[test]
    fn an_open_volume_sees_the_sky_on_every_axis() {
        let scene = VoxelScene::new(Vec3::splat(-4.0), Vec3::splat(4.0), 0.5);
        let mut volume = BounceVolume::new(Vec3::ZERO, Quat::IDENTITY, Vec3::splat(2.0), [2; 3]);
        let settings = BounceSettings {
            sky: SkyMap::uniform([0.5, 0.25, 0.1]),
            ..BounceSettings::default()
        };
        volume.update_all(&scene, &[], &settings);
        for cube in volume.grid().cubes {
            for rgb in cube {
                for (got, want) in rgb.iter().zip([0.5, 0.25, 0.1]) {
                    assert!((got - want).abs() < 1e-4, "{rgb:?}");
                }
            }
        }
        let at = volume.sample(Vec3::new(0.3, -0.2, 0.9), Vec3::new(1.0, 1.0, 0.0));
        assert!((at[0] - 0.5).abs() < 1e-4, "{at:?}");
    }

    #[test]
    fn a_sky_map_reads_back_each_texel_along_its_direction() {
        let size = 4;
        let map = SkyMap::from_fn(size, |d| d.to_array());
        for face in 0..6 {
            for j in 0..size {
                for i in 0..size {
                    let dir = SkyMap::texel_direction(face, i, j, size);
                    assert_eq!(map.lookup(dir), dir.to_array(), "face {face} {i},{j}");
                }
            }
        }
        assert_eq!(
            SkyMap::uniform([1.0, 2.0, 3.0]).lookup(Vec3::new(0.3, -0.9, 0.1)),
            [1.0, 2.0, 3.0]
        );
    }

    #[test]
    fn a_sky_map_keeps_the_horizon_where_it_is() {
        // Blue above the horizon, a dim ground below: a surface facing each
        // way gathers from the map about what it would from the sky.
        let sky = |d: Vec3| {
            if d.y > 0.0 {
                [0.2, 0.4, 1.0]
            } else {
                [0.05; 3]
            }
        };
        let map = SkyMap::from_fn(8, sky);
        let gathered = |light: &dyn Fn(Vec3) -> [f32; 3], n: Vec3| {
            let dirs = ray_directions(4096, 1);
            let sum: f32 = dirs.iter().map(|d| light(*d)[2] * d.dot(n).max(0.0)).sum();
            sum / dirs.len() as f32
        };
        let read = |d: Vec3| map.lookup(d);
        for n in [
            Vec3::X,
            Vec3::Y,
            -Vec3::Y,
            -Vec3::Z,
            Vec3::new(0.6, -0.8, 0.0),
        ] {
            let (want, got) = (gathered(&sky, n), gathered(&read, n));
            assert!((got - want).abs() < want * 0.1, "{n}: {got} vs {want}");
        }
    }

    #[test]
    fn a_probe_under_open_sky_is_lit_from_above_only() {
        // A grey floor under a sky that is bright above the horizon and
        // black below: the probe's +Y gets the sky, -Y only the floor's
        // bounce of it, and the sky's key moves the volume when it changes.
        let mut scene = VoxelScene::new(Vec3::splat(-4.0), Vec3::splat(4.0), 0.25);
        scene.fill_box(
            Vec3::new(0.0, -1.5, 0.0),
            Quat::IDENTITY,
            Vec3::new(4.0, 0.5, 4.0),
            Surface {
                albedo: [0.3; 3],
                emission: [0.0; 3],
            },
        );
        let sky = SkyMap::from_fn(8, |dir| if dir.y > 0.0 { [1.0; 3] } else { [0.0; 3] });
        let settings = BounceSettings {
            sky: sky.clone(),
            ..BounceSettings::default()
        };
        let mut volume = BounceVolume::new(
            Vec3::new(0.0, 0.5, 0.0),
            Quat::IDENTITY,
            Vec3::new(4.0, 2.5, 4.0),
            [2; 3],
        );
        // The floor's share comes back through the feedback, a pass late.
        for _ in 0..4 {
            volume.notice(scene_key(&scene, &[], &sky));
            volume.update_all(&scene, &[], &settings);
        }
        let up = volume.sample(Vec3::ZERO, Vec3::Y)[0];
        let down = volume.sample(Vec3::ZERO, -Vec3::Y)[0];
        assert!(up > 0.7, "up {up}");
        assert!(down > 0.1 && down < up * 0.5, "down {down}, up {up}");
        let dark = SkyMap::black();
        assert_ne!(scene_key(&scene, &[], &sky), scene_key(&scene, &[], &dark));
    }

    #[test]
    fn a_probe_matches_the_reference_under_a_lit_ceiling() {
        // A grey slab above, lit from below by a lamp: the probe under it
        // sees the slab's bounce from +Y and nothing from -Y.
        let mut scene = VoxelScene::new(Vec3::splat(-6.0), Vec3::splat(6.0), 0.25);
        scene.fill_box(
            Vec3::new(0.0, 3.0, 0.0),
            Quat::IDENTITY,
            Vec3::new(5.0, 0.25, 5.0),
            GREY,
        );
        let lights = [BounceLight::Point {
            position: Vec3::new(0.0, 0.5, 0.0),
            intensity: [200.0; 3],
            range: 100.0,
        }];
        let settings = BounceSettings {
            rays: 256,
            ..BounceSettings::default()
        };
        let mut volume = BounceVolume::new(Vec3::ZERO, Quat::IDENTITY, Vec3::splat(0.5), [1; 3]);
        for _ in 0..4 {
            volume.update_all(&scene, &lights, &settings);
        }
        let probe = volume.grid().cubes[0];
        let truth = reference(
            &scene,
            &lights,
            &SkyMap::black(),
            Vec3::ZERO,
            Vec3::Y,
            4096,
            1,
            7,
        );
        let error = (probe[2][0] - truth[0]).abs() / truth[0];
        assert!(error < 0.1, "probe {:?} reference {truth:?}", probe[2]);
        assert!(probe[3][0] < truth[0] * 0.05, "{:?}", probe[3]);
    }

    #[test]
    fn rays_cover_the_sphere_evenly() {
        let dirs = ray_directions(256, 3);
        let mean = dirs.iter().copied().sum::<Vec3>() / dirs.len() as f32;
        assert!(mean.length() < 0.02, "{mean:?}");
        assert!(dirs.iter().all(|d| (d.length() - 1.0).abs() < 1e-4));
    }
}
