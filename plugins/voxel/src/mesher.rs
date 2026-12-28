//! The cube mesher: visible faces only, merged into rectangles.
//!
//! A face is drawn where a solid cell borders air (or the edge of the world),
//! and neighbouring faces of one material on one plane become a single quad,
//! so a flat field is a handful of triangles. Faces cross chunk boundaries by
//! asking the grid, so a chunk meshes the same whatever its neighbours hold.
//! Glowing materials go in a group of their own each, since the world gives
//! emission to a whole mesh. Positions are in the chunk's own frame.

use crate::grid::Grid;
#[cfg(test)]
use crate::grid::SECTION;
use crate::palette::Palette;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// One mesh's worth of a chunk: the lit surfaces together, or one glowing
/// material.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Group {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub colors: Vec<f32>,
    pub indices: Vec<u32>,
    /// One uv per vertex when the group draws a texture, else empty.
    pub uvs: Vec<f32>,
    /// Project asset path of that texture, if any.
    pub texture: Option<String>,
    pub tile_texture: bool,
    /// How the group draws: solid, alpha-tested or blended.
    pub layer: crate::registry::Layer,
    /// Vertex alpha for a translucent group; 1 otherwise.
    pub alpha: Option<f32>,
    /// The texture array layer per vertex, when `texture` is `ARRAY`.
    pub layers: Vec<u32>,
}

/// The texture key of a group whose cube faces read the block set's texture
/// array: their uvs tile across merged faces and `layers` picks the image.
pub(crate) const ARRAY: &str = "\u{1}layers";

/// How faces are lit and which neighbours hide them.
#[derive(Clone, Copy, Default)]
pub(crate) struct Shading<'a> {
    /// The light around the region and the time of day; full light without.
    pub light: Option<(&'a crate::light::LightField, f32)>,
    /// Which blocks are see-through; without, every block hides a face.
    pub rules: Option<&'a crate::light::LightRules>,
    /// The block set's textures, sorted, when cube faces use a texture array.
    pub array: Option<&'a [String]>,
    /// See-through states mapped to their type, so water levels share faces.
    pub family: Option<&'a BTreeMap<crate::grid::Block, crate::grid::Block>>,
    /// Blocks whose face textures follow their neighbours.
    pub looks: Option<&'a crate::registry::Looks>,
    /// Sunlight colored by the see-through blocks it crossed.
    pub sun: Option<&'a crate::light::SunTint>,
    /// Fluid levels; with them a fluid draws at its level's height.
    pub water: Option<&'a crate::water::Levels>,
    pub candidates: Option<&'a FaceRows>,
    pub ambient: Option<u8>,
    pub texture_seed: Option<u32>,
    /// Sparse cosmetic cell tint overrides (quantized sRGB).
    pub paint: Option<&'a BTreeMap<[i32; 3], [u8; 3]>>,
}

impl Shading<'_> {
    fn level(&self, cell: [i32; 3]) -> u8 {
        self.light.map_or_else(
            || self.ambient.unwrap_or(crate::light::MAX),
            |(field, day)| field.level(cell, day),
        )
    }

    /// The sun tint index of `cell`, 0 for white.
    fn tint(&self, cell: [i32; 3]) -> u8 {
        self.sun.map_or(0, |sun| sun.at(cell))
    }

    fn tinted(&self, color: [f32; 3], tint: u8) -> [f32; 3] {
        match self.sun {
            Some(sun) if tint > 0 => [0, 1, 2].map(|c| color[c] * sun.tints[usize::from(tint)][c]),
            _ => color,
        }
    }

    /// The color a face takes in the light of `cell`.
    fn lit(&self, color: [f32; 3], cell: [i32; 3]) -> [f32; 3] {
        let b = crate::light::brightness(self.level(cell));
        self.tinted(color.map(|c| c * b), self.tint(cell))
    }

    /// Lit by the brightest cell beside `cell`, for a block that fills it.
    fn lit_around(&self, color: [f32; 3], cell: [i32; 3]) -> [f32; 3] {
        let level = [
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ]
        .iter()
        .map(|d| self.level([cell[0] + d[0], cell[1] + d[1], cell[2] + d[2]]))
        .max()
        .unwrap_or(crate::light::MAX);
        color.map(|c| c * crate::light::brightness(level))
    }

    /// The appearance mask of block `m`'s face at `cell`: bit 1 +u, 2 -u,
    /// 4 +v, 8 -v, set where that in-plane neighbour meets the look's rule.
    fn join(
        &self,
        m: crate::grid::Block,
        cell: [i32; 3],
        axis: usize,
        sign: i32,
        at: &impl Fn([i32; 3]) -> crate::grid::Block,
    ) -> u8 {
        use crate::registry::Connect;
        let Some(looks) = self.looks else {
            return 0;
        };
        let face = face_name(axis, sign);
        if let Some(key) = looks.variation(m, cell, face) {
            return key;
        }
        let Some((connect, kind)) = looks.rule(m, face) else {
            return 0;
        };
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut mask = 0;
        for (bit, (a, d)) in [(u, 1), (u, -1), (v, 1), (v, -1)].into_iter().enumerate() {
            let mut n = cell;
            n[a] += d;
            let other = at(n);
            let joins = match connect {
                Connect::Same => looks.kind(other) == Some(kind),
                Connect::Open => !self.hides(m, other),
            };
            if joins {
                mask |= 1 << bit;
            }
        }
        mask
    }

    /// Whether neighbour `n` hides the face of block `m` it touches.
    fn hides(&self, m: crate::grid::Block, n: crate::grid::Block) -> bool {
        // Alpha-tested foliage needs the next leaf behind a gap.
        if m == crate::palette::LEAVES && n == m && self.rules.is_some_and(|r| r.is_clear(m)) {
            return false;
        }
        let kin = || {
            self.family
                .is_some_and(|f| f.get(&n).is_some_and(|t| f.get(&m) == Some(t)))
        };
        n != 0 && (n == m || kin() || self.rules.is_none_or(|r| !r.is_clear(n)))
    }
}

/// A rectangle of one material on one plane, in cells.
pub(crate) struct Quad {
    pub(crate) axis: usize,
    pub(crate) sign: i32,
    pub(crate) plane: i32,
    pub(crate) at: [i32; 2],
    pub(crate) size: [i32; 2],
    pub(crate) color: [f32; 3],
    /// The connected mask or variation index shared by all faces of this quad.
    pub(crate) look: u8,
}

#[derive(Default)]
struct FaceUv {
    turn: u8,
    surface: bool,
}

fn turn_uv([u, v]: [f32; 2], key: u8) -> [f32; 2] {
    match key & 3 {
        1 => [-v, u],
        2 => [-u, -v],
        3 => [v, -u],
        _ => [u, v],
    }
}

impl Group {
    #[cfg(test)]
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }

    /// Project before scaling. The two axes follow the greedy cube winding.
    fn push_face(
        &mut self,
        points: &[[f32; 3]],
        normal: [f32; 3],
        color: [f32; 3],
        at: [f32; 3],
        voxel: f32,
        uv: FaceUv,
    ) {
        if self.texture.is_some() {
            let axis = face_axis(normal);
            let [u, v] = [(axis + 1) % 3, (axis + 2) % 3];
            // Wedge slopes and prism walls each tilt along just one projected axis.
            let mut scale = [1.; 2];
            if uv.surface && normal[axis].abs() < 1. {
                scale[usize::from(normal[v] != 0.)] = normal[axis].abs().recip();
            }
            for p in points {
                self.uvs
                    .extend(turn_uv([p[u] * scale[0], p[v] * scale[1]], uv.turn));
            }
        }
        let points: Vec<_> = points
            .iter()
            .map(|p| [0, 1, 2].map(|a| (at[a] + p[a]) * voxel))
            .collect();
        self.push_poly(&points, normal, color);
    }

    fn push(&mut self, quad: &Quad, voxel: f32) {
        let [w, h] = quad.size;
        let a = quad.at;
        self.push_rect(
            quad.axis,
            quad.sign,
            quad.plane as f32,
            [a[0] as f32, a[1] as f32],
            [(a[0] + w) as f32, (a[1] + h) as f32],
            quad.color,
            voxel,
        );
    }

    /// A flat convex polygon of three or more points, wound counter-clockwise
    /// seen from the side `normal` points to. Positions are already scaled.
    pub(crate) fn push_poly(&mut self, points: &[[f32; 3]], normal: [f32; 3], color: [f32; 3]) {
        let base = self.positions.len() as u32 / 3;
        let alpha = self.alpha.unwrap_or(1.0);
        for p in points {
            self.positions.extend(p);
            self.normals.extend(normal);
            let [r, g, b] = color;
            self.colors.extend([r, g, b, alpha]);
        }
        let (a, b, c) = (points[0], points[1], points[2]);
        let (e1, e2) = (
            [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
            [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
        );
        let cross = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let facing = cross[0] * normal[0] + cross[1] * normal[1] + cross[2] * normal[2];
        for i in 1..points.len() as u32 - 1 {
            let tri = if facing >= 0.0 {
                [0, i, i + 1]
            } else {
                [0, i + 1, i]
            };
            self.indices.extend(tri.map(|t| base + t));
        }
    }

    /// A rectangle on the plane `plane` across `axis` (all in cells from the
    /// chunk's corner), spanning `lo` to `hi` on the next two axes.
    #[allow(clippy::too_many_arguments)]
    fn push_rect(
        &mut self,
        axis: usize,
        sign: i32,
        plane: f32,
        lo: [f32; 2],
        hi: [f32; 2],
        color: [f32; 3],
        voxel: f32,
    ) {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let base = self.positions.len() as u32 / 3;
        let mut normal = [0.0; 3];
        normal[axis] = sign as f32;
        let alpha = self.alpha.unwrap_or(1.0);
        for (pu, pv) in [
            (lo[0], lo[1]),
            (hi[0], lo[1]),
            (hi[0], hi[1]),
            (lo[0], hi[1]),
        ] {
            let mut p = [0.0; 3];
            p[axis] = plane * voxel;
            p[u] = pu * voxel;
            p[v] = pv * voxel;
            self.positions.extend(p);
            self.normals.extend(normal);
            let [r, g, b] = color;
            self.colors.extend([r, g, b, alpha]);
        }
        if self.texture.is_some() {
            let [w, h] = [hi[0] - lo[0], hi[1] - lo[1]];
            self.uvs.extend([0., 0., w, 0., w, h, 0., h]);
        }
        // u x v = axis, so this order is counter-clockwise seen from +axis.
        let order: [u32; 6] = if sign > 0 {
            [0, 1, 2, 0, 2, 3]
        } else {
            [0, 2, 1, 0, 3, 2]
        };
        self.indices.extend(order.map(|i| base + i));
    }
}

/// A chunk's meshes, keyed by the glowing material (`None` for the lit
/// group). A chunk with nothing to draw gives none.
#[cfg(test)]
pub fn mesh_chunk(
    grid: &Grid,
    palette: &Palette,
    chunk: [i32; 3],
    voxel: f32,
) -> BTreeMap<Option<crate::grid::Block>, Group> {
    mesh_region(
        grid,
        palette,
        chunk.map(|c| c * SECTION),
        [SECTION; 3],
        voxel,
    )
}

pub(crate) fn mesh_region(
    grid: &Grid,
    palette: &Palette,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
) -> BTreeMap<Option<crate::grid::Block>, Group> {
    // Without a registry no face is textured, so the texture key is empty.
    mesh_region_with(grid, palette, None, Shading::default(), base, extent, voxel)
        .into_iter()
        .map(|((glow, _), group)| (glow, group))
        .collect()
}

// Packed terrain already has a visual mesh. Merge collision across texture and block boundaries.
pub(crate) fn terrain_collider(
    grid: &Grid,
    palette: &Palette,
    registry: &crate::registry::Registry,
    base: [i32; 3],
    extent: [i32; 3],
) -> BTreeMap<(Option<crate::grid::Block>, Option<String>), Group> {
    let width = extent.map(|n| (n + 2) as usize);
    let mut cells = grid.halo_cubes(base, extent);
    for id in &mut cells {
        *id = u16::from(*id != 0 && registry.get(*id).is_none_or(|d| d.collide));
    }
    let rows = FaceRows::new(&cells, width, None);
    mesh_cubes_with(
        palette,
        None,
        Shading {
            candidates: Some(&rows),
            ..Default::default()
        },
        base,
        extent,
        1.,
        |cell| {
            let at = [0, 1, 2].map(|a| (cell[a] - base[a] + 1) as usize);
            cells[(at[2] * width[1] + at[1]) * width[0] + at[0]]
        },
        |_, _, _, _| false,
    )
}

/// Same as `mesh_region`, with per-face block textures from the registry
/// when given. Groups are keyed by glowing material and texture path, so
/// faces with different textures never merge into one mesh.
pub(crate) fn mesh_region_with<'a>(
    grid: &'a Grid,
    palette: &Palette,
    registry: Option<&crate::registry::Registry>,
    shading: Shading<'a>,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
) -> BTreeMap<(Option<crate::grid::Block>, Option<String>), Group> {
    mesh_region_lod(grid, palette, registry, shading, base, extent, voxel, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn mesh_region_lod<'a>(
    grid: &'a Grid,
    palette: &Palette,
    registry: Option<&crate::registry::Registry>,
    mut shading: Shading<'a>,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
    stride: Option<usize>,
) -> BTreeMap<(Option<crate::grid::Block>, Option<String>), Group> {
    if shading.paint.is_none() && grid.has_paint_tints() {
        shading.paint = Some(grid.paint_tints_map());
    }
    // Only the far renderer simplifies cells. The authoritative grid stays untouched.
    // Sample the tile and its face halo once, a section slice at a time,
    // instead of looking up each voxel for all six face directions. Faces
    // read only face neighbours, so the halo's edges and corners go unread.
    let width = extent.map(|n| (n + 2) as usize);
    let mut cells = grid.halo_cubes(base, extent);
    if let Some(stride) = stride.filter(|s| *s > 1) {
        crate::lod_far::simplify(
            &mut cells,
            width,
            stride,
            registry,
            grid.procedural_infinite(),
        );
    }
    // Fluids draw at their surface below, not as cubes.
    let mut has_water = false;
    if let Some(water) = shading.water {
        for material in &mut cells {
            if water.is_fluid(*material) {
                has_water = true;
                *material = 0;
            }
        }
    }
    let candidates = width
        .iter()
        .all(|&n| n <= 34)
        .then(|| FaceRows::new(&cells, width, shading.rules));
    let mut groups = mesh_cubes_with(
        palette,
        registry,
        Shading {
            candidates: candidates.as_ref(),
            ..shading
        },
        base,
        extent,
        voxel,
        |cell| {
            let at = [0, 1, 2].map(|a| (cell[a] - base[a] + 1) as usize);
            cells[(at[2] * width[1] + at[1]) * width[0] + at[0]]
        },
        |material, next, axis, sign| carved_side_hides(grid, &shading, material, next, axis, sign),
    );
    if shading.ambient.is_some() {
        for ((material, _), group) in &mut groups {
            if material.is_none() {
                crate::lod_far::occlude(group, &cells, width, voxel, shading.rules);
            }
        }
    }
    mesh_shapes_inner(
        grid,
        palette,
        registry,
        shading,
        base,
        extent,
        voxel,
        false,
        &mut TupleGroups::Textured(&mut groups),
    );
    if let Some(levels) = shading.water.filter(|_| has_water || !grid.plain_cubes()) {
        water_faces(
            grid,
            palette,
            registry,
            shading,
            levels,
            base,
            extent,
            voxel,
            &mut groups,
        );
    }
    // Custom mesh models draw over their cell's cube faces.
    if let Some(reg) = registry.filter(|r| {
        r.defs()
            .any(|b| matches!(b.model, crate::registry::BlockModel::Mesh { .. }))
    }) {
        emit_custom_models(
            palette,
            reg,
            shading,
            base,
            extent,
            voxel,
            |cell| {
                let at = [0, 1, 2].map(|a| (cell[a] - base[a] + 1) as usize);
                cells[(at[2] * width[1] + at[1]) * width[0] + at[0]]
            },
            &mut groups,
        );
    }
    groups
}

/// The face a quad points to: top, bottom or side.
pub(crate) fn face_name(axis: usize, sign: i32) -> &'static str {
    if axis == 1 {
        if sign > 0 { "top" } else { "bottom" }
    } else {
        "side"
    }
}

pub(crate) fn mesh_cubes(
    palette: &Palette,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
    material_at: impl Fn([i32; 3]) -> crate::grid::Block,
) -> BTreeMap<Option<crate::grid::Block>, Group> {
    let mut groups: BTreeMap<Option<crate::grid::Block>, Group> = BTreeMap::new();
    cube_quads(
        palette,
        Shading::default(),
        base,
        extent,
        material_at,
        |_, _, _, _| false,
        |quad, material| {
            let look = palette.get(material).unwrap();
            let key = (look.emission > 0.0).then_some(material);
            groups.entry(key).or_default().push(&quad, voxel);
        },
    );
    groups
}

/// Same as `mesh_cubes`, with one group per (material, face texture).
pub(crate) fn mesh_cubes_with(
    palette: &Palette,
    registry: Option<&crate::registry::Registry>,
    shading: Shading,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
    material_at: impl Fn([i32; 3]) -> crate::grid::Block,
    covered: impl Fn(crate::grid::Block, [i32; 3], usize, i32) -> bool,
) -> BTreeMap<(Option<crate::grid::Block>, Option<String>), Group> {
    let mut groups: BTreeMap<(Option<crate::grid::Block>, Option<String>), Group> = BTreeMap::new();
    cube_quads(
        palette,
        shading,
        base,
        extent,
        material_at,
        covered,
        |mut quad, material| {
            let def = registry.and_then(|reg| reg.get(material));
            let face = face_name(quad.axis, quad.sign);
            let tile = def.and_then(|d| registry?.pack.tile(&d.name, face));
            if let Some(tile) = tile
                && let Some(m) = palette.get(material)
            {
                for i in 0..3 {
                    quad.color[i] *= tile.tint[i] / m.color[i].max(0.001);
                }
            }
            if shading.texture_seed.is_some() {
                // Match the directional skylight in the distant terrain material.
                let sky = match (quad.axis, quad.sign) {
                    (1, 1) => 1.,
                    (0, _) => 0.54,
                    _ => 0.76,
                };
                quad.color = quad.color.map(|c| c * sky);
            }
            let variation = def.and_then(|d| d.texture_variation.as_ref());
            let texture = def.and_then(|def| {
                def.appearance
                    .as_ref()
                    .filter(|_| shading.looks.is_some())
                    .and_then(|a| a.tile(face, quad.look))
                    .or_else(|| variation.and_then(|v| v.tile(quad.look)))
                    .or_else(|| def.texture_face(face))
            });
            let g = face_group(
                &mut groups,
                palette,
                def,
                material,
                texture,
                shading.array,
                4,
            );
            g.push(&quad, voxel);
            if texture.is_some() && (tile.is_some() || shading.texture_seed.is_some()) {
                let start = g.uvs.len() - 8;
                for uv in g.uvs[start..].chunks_exact_mut(2) {
                    if quad.axis == 0 {
                        uv.swap(0, 1);
                    }
                    if quad.axis != 1 {
                        uv[1] = -uv[1];
                    }
                }
            }
            if texture.is_some()
                && (variation.is_some() || shading.texture_seed.is_some())
                && quad.look & 3 != 0
            {
                let start = g.uvs.len() - 8;
                for uv in g.uvs[start..].chunks_exact_mut(2) {
                    uv.copy_from_slice(&turn_uv([uv[0], uv[1]], quad.look));
                }
            }
        },
    );
    groups
}

/// Each fluid cell in the region drawn up to its surface: a top at its
/// height unless the same fluid sits on it, and sides only where they show,
/// down to a lower neighbour's surface or the floor.
#[allow(clippy::too_many_arguments)]
fn water_faces(
    grid: &Grid,
    palette: &Palette,
    registry: Option<&crate::registry::Registry>,
    shading: Shading,
    levels: &crate::water::Levels,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
    groups: &mut BTreeMap<(Option<crate::grid::Block>, Option<String>), Group>,
) {
    for z in 0..extent[2] {
        for y in 0..extent[1] {
            for x in 0..extent[0] {
                let cell = [base[0] + x, base[1] + y, base[2] + z];
                let Some(water) = levels.at(grid, cell) else {
                    continue;
                };
                let id = grid.get(cell);
                let Some(look) = palette.get(id) else {
                    continue;
                };
                let mut color = shading.lit(look.color, cell);
                // Match the depth bands of the distant lake surface.
                if id == 28
                    && registry
                        .and_then(|r| r.get(id))
                        .is_some_and(|d| d.layer == crate::registry::Layer::Cutout)
                {
                    let deep = [3, 7]
                        .into_iter()
                        .filter(|d| levels.is_fluid(grid.get([cell[0], cell[1] - d, cell[2]])))
                        .count();
                    color = color.map(|v| v * (0.95 * (1. - 0.145 * deep as f32)));
                }
                let h = water.height;
                // How low a face toward `d` reaches, or None where it is hidden.
                let shown = |d: [i32; 3]| -> Option<f32> {
                    let next = [cell[0] + d[0], cell[1] + d[1], cell[2] + d[2]];
                    if let Some(other) = levels.at(grid, next)
                        && other.family == water.family
                    {
                        return (d[1] == 0 && other.height < h).then_some(other.height);
                    }
                    let block = grid.get(next);
                    // The surface stays open to a solid cell resting on it.
                    let hidden = d[1] <= 0
                        && block != 0
                        && !levels.is_fluid(block)
                        && grid.is_full(next)
                        && shading.hides(id, block);
                    (!hidden).then_some(0.0)
                };
                let mut faces: Vec<(Vec<[f32; 3]>, [f32; 3])> = Vec::new();
                if shown([0, 1, 0]).is_some() {
                    faces.push((
                        vec![[0.0, h, 0.0], [0.0, h, 1.0], [1.0, h, 1.0], [1.0, h, 0.0]],
                        [0.0, 1.0, 0.0],
                    ));
                }
                if shown([0, -1, 0]).is_some() {
                    faces.push((
                        vec![
                            [0.0, 0.0, 0.0],
                            [1.0, 0.0, 0.0],
                            [1.0, 0.0, 1.0],
                            [0.0, 0.0, 1.0],
                        ],
                        [0.0, -1.0, 0.0],
                    ));
                }
                for (axis, sign) in [(0usize, 1i32), (0, -1), (2, 1), (2, -1)] {
                    let mut d = [0; 3];
                    d[axis] = sign;
                    let Some(lo) = shown(d) else {
                        continue;
                    };
                    let plane = if sign > 0 { 1.0 } else { 0.0 };
                    let other = 2 - axis;
                    let corner = |u: f32, v: f32| {
                        let mut p = [0.0; 3];
                        p[axis] = plane;
                        p[other] = u;
                        p[1] = v;
                        p
                    };
                    let mut normal = [0.0; 3];
                    normal[axis] = sign as f32;
                    faces.push((
                        vec![
                            corner(0.0, lo),
                            corner(1.0, lo),
                            corner(1.0, h),
                            corner(0.0, h),
                        ],
                        normal,
                    ));
                }
                let def = registry.and_then(|reg| reg.get(id));
                let at = [x as f32, y as f32, z as f32];
                for (mut points, normal) in faces {
                    // Wind each face counter-clockwise seen from outside.
                    let e1 = [0, 1, 2].map(|a| points[1][a] - points[0][a]);
                    let e2 = [0, 1, 2].map(|a| points[2][a] - points[0][a]);
                    let cross = [
                        e1[1] * e2[2] - e1[2] * e2[1],
                        e1[2] * e2[0] - e1[0] * e2[2],
                        e1[0] * e2[1] - e1[1] * e2[0],
                    ];
                    if (0..3).map(|a| cross[a] * normal[a]).sum::<f32>() < 0.0 {
                        points.reverse();
                    }
                    let texture = def.and_then(|d| d.texture_face(face_for_normal(normal)));
                    face_group(
                        groups,
                        palette,
                        def,
                        id,
                        texture,
                        shading.array,
                        points.len(),
                    )
                    .push_face(
                        &points,
                        normal,
                        color,
                        at,
                        voxel,
                        FaceUv::default(),
                    );
                }
            }
        }
    }
}

/// Pick the same tile for a greedy quad, an inset polygon or a fluid face.
fn face_group<'g>(
    groups: &'g mut BTreeMap<(Option<crate::grid::Block>, Option<String>), Group>,
    palette: &Palette,
    def: Option<&crate::registry::BlockDef>,
    material: crate::grid::Block,
    texture: Option<&str>,
    array: Option<&[String]>,
    vertices: usize,
) -> &'g mut Group {
    if let (Some(path), Some(layers)) = (texture, array)
        && let Ok(layer) = layers.binary_search_by(|s| s.as_str().cmp(path))
    {
        let group = group_for(groups, palette, def, material, Some(ARRAY.into()));
        group
            .layers
            .extend(std::iter::repeat_n(layer as u32, vertices));
        group
    } else {
        let group = group_for(groups, palette, def, material, texture.map(str::to_owned));
        group.tile_texture = texture.is_some();
        group
    }
}

/// The group a block's faces go in: glowing and see-through blocks get one
/// of their own, since a mesh has one emission and one blend.
fn group_for<'g>(
    groups: &'g mut BTreeMap<(Option<crate::grid::Block>, Option<String>), Group>,
    palette: &Palette,
    def: Option<&crate::registry::BlockDef>,
    material: crate::grid::Block,
    texture: Option<String>,
) -> &'g mut Group {
    use crate::registry::Layer;
    let glows = palette
        .get(material)
        .is_some_and(|look| look.emission > 0.0);
    let layer = def.map_or(Layer::Opaque, |d| d.layer);
    let solid = def.is_none_or(|d| d.collide);
    let key = (glows || layer != Layer::Opaque || !solid).then_some(material);
    let group = groups.entry((key, texture.clone())).or_default();
    if group.texture.is_none() {
        group.texture = texture;
    }
    group.layer = layer;
    if layer == Layer::Translucent {
        group.alpha = def.map(|d| d.opacity);
    }
    group
}

/// Each bit marks a possible exposed face in a greedy mesher row.
/// Translucent neighbours and carved cells still take the material checks.
pub(crate) struct FaceRows(Vec<u32>);

impl FaceRows {
    fn new(
        cells: &[crate::grid::Block],
        [nx, ny, nz]: [usize; 3],
        rules: Option<&crate::light::LightRules>,
    ) -> Self {
        debug_assert!(nx <= 34 && ny <= 34 && nz <= 34);
        let mut rows = vec![(0u64, 0u64); ny * nz];
        for (line, row) in cells.chunks_exact(nx).zip(&mut rows) {
            for (x, &m) in line.iter().enumerate() {
                if m != 0 {
                    row.0 |= 1 << x;
                    if rules.is_none_or(|r| !r.is_clear(m)) {
                        row.1 |= 1 << x;
                    }
                }
            }
        }
        let mut faces = Self(vec![0; 6 * 32 * 32]);
        let interior = (1u64 << (nx - 1)) - 2;
        for z in 1..nz - 1 {
            for y in 1..ny - 1 {
                let i = z * ny + y;
                let (filled, opaque) = rows[i];
                if filled & interior == 0 {
                    continue;
                }
                let hidden = [
                    opaque >> 1,
                    opaque << 1,
                    rows[i + 1].1,
                    rows[i - 1].1,
                    rows[i + ny].1,
                    rows[i - ny].1,
                ];
                for (face, mask) in hidden.into_iter().enumerate() {
                    let axis = face / 2;
                    let mut bits = (filled & interior & !mask) >> 1;
                    while bits != 0 {
                        let at = [bits.trailing_zeros() as usize, y - 1, z - 1];
                        let offset = (face * 32 + at[axis]) * 32 + at[(axis + 2) % 3];
                        faces.0[offset] |= 1 << at[(axis + 1) % 3];
                        bits &= bits - 1;
                    }
                }
            }
        }
        faces
    }
}

pub(crate) fn cube_quads(
    palette: &Palette,
    shading: Shading,
    base: [i32; 3],
    extent: [i32; 3],
    material_at: impl Fn([i32; 3]) -> crate::grid::Block,
    covered: impl Fn(crate::grid::Block, [i32; 3], usize, i32) -> bool,
    mut emit: impl FnMut(Quad, crate::grid::Block),
) {
    for axis in 0..3 {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        for sign in [1, -1] {
            let n = extent[u] as usize;
            let rows = extent[v] as usize;
            // Low 32 bits: material (16), light (4), look (4), sun tint (8).
            // Upper 32 bits: slice-local cosmetic paint index (0 = unpainted),
            // so painted cells never greedy-merge with unpainted neighbours.
            let mut mask = vec![0u64; n * rows];
            let mut paint_palette: Vec<[u8; 3]> = Vec::new();
            for slice in 0..extent[axis] {
                mask.fill(0);
                paint_palette.clear();
                let mut populated = false;
                for j in 0..extent[v] {
                    let face = axis * 2 + usize::from(sign < 0);
                    let mut row = shading
                        .candidates
                        .map(|f| f.0[(face * 32 + slice as usize) * 32 + j as usize]);
                    let mut cursor = 0;
                    while cursor < extent[u] {
                        let i = if let Some(bits) = row.as_mut() {
                            if *bits == 0 {
                                break;
                            }
                            let i = bits.trailing_zeros() as i32;
                            *bits &= *bits - 1;
                            i
                        } else {
                            cursor
                        };
                        cursor = i + 1;
                        let mut at = [0; 3];
                        at[axis] = slice;
                        at[u] = i;
                        at[v] = j;
                        let cell = [base[0] + at[0], base[1] + at[1], base[2] + at[2]];
                        let material = material_at(cell);
                        if material == 0 {
                            continue;
                        }
                        let mut next = cell;
                        next[axis] += sign;
                        if !shading.hides(material, material_at(next))
                            && !covered(material, next, axis, -sign)
                        {
                            let level = u64::from(shading.level(next));
                            // Include orientation in the greedy merge key on unconnected terrain.
                            let look = u64::from(match shading.texture_seed {
                                Some(seed) => crate::pack::orientation(
                                    seed,
                                    cell,
                                    crate::pack::turns(material, axis == 1 && sign > 0),
                                ),
                                None => shading.join(material, cell, axis, sign, &material_at),
                            });
                            let tint = u64::from(shading.tint(next));
                            let paint_idx = match shading.paint.and_then(|p| p.get(&cell)) {
                                Some(&rgb) => {
                                    let idx = paint_palette
                                        .iter()
                                        .position(|p| *p == rgb)
                                        .unwrap_or_else(|| {
                                            paint_palette.push(rgb);
                                            paint_palette.len() - 1
                                        });
                                    (idx as u64) + 1
                                }
                                None => 0,
                            };
                            populated = true;
                            mask[j as usize * n + i as usize] = u64::from(material)
                                | level << 16
                                | look << 20
                                | tint << 24
                                | paint_idx << 32;
                        }
                    }
                }
                if !populated {
                    continue;
                }
                for j in 0..rows {
                    let mut i = 0;
                    while i < n {
                        let key = mask[j * n + i];
                        if key == 0 {
                            i += 1;
                            continue;
                        }
                        let material = (key & 0xffff) as crate::grid::Block;
                        let level = (key >> 16 & 0xf) as u8;
                        let joined = (key >> 20 & 0xf) as u8;
                        let tint = (key >> 24 & 0xff) as u8;
                        let paint_idx = (key >> 32) as usize;
                        let mut w = 1;
                        while i + w < n && mask[j * n + i + w] == key {
                            w += 1;
                        }
                        let mut h = 1;
                        while j + h < rows && (i..i + w).all(|k| mask[(j + h) * n + k] == key) {
                            h += 1;
                        }
                        for row in j..j + h {
                            mask[row * n + i..row * n + i + w].fill(0);
                        }
                        if let Some(look) = palette.get(material) {
                            let base_color = if paint_idx > 0 {
                                let rgb = paint_palette[paint_idx - 1];
                                rgb.map(|c| {
                                    let s = f32::from(c) / 255.0;
                                    if s <= 0.04045 {
                                        s / 12.92
                                    } else {
                                        ((s + 0.055) / 1.055).powf(2.4)
                                    }
                                })
                            } else {
                                look.color
                            };
                            emit(
                                Quad {
                                    axis,
                                    sign,
                                    plane: slice + i32::from(sign > 0),
                                    at: [i as i32, j as i32],
                                    size: [w as i32, h as i32],
                                    color: shading.tinted(
                                        base_color.map(|c| c * crate::light::brightness(level)),
                                        tint,
                                    ),
                                    look: joined,
                                },
                                material,
                            );
                        }
                        i += w;
                    }
                }
            }
        }
    }
}

pub(crate) fn mesh_shapes(
    grid: &Grid,
    palette: &Palette,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
    smooth: bool,
    groups: &mut BTreeMap<Option<crate::grid::Block>, Group>,
) {
    mesh_shapes_inner(
        grid,
        palette,
        None,
        Shading::default(),
        base,
        extent,
        voxel,
        smooth,
        &mut TupleGroups::Plain(groups),
    );
}

fn face_axis(normal: [f32; 3]) -> usize {
    let [x, y, z] = normal.map(f32::abs);
    if y >= x && y >= z {
        1
    } else if x >= z {
        0
    } else {
        2
    }
}

pub(crate) fn face_for_normal(normal: [f32; 3]) -> &'static str {
    face_name(face_axis(normal), if normal[1] >= 0. { 1 } else { -1 })
}

enum TupleGroups<'a> {
    Plain(&'a mut BTreeMap<Option<crate::grid::Block>, Group>),
    Textured(&'a mut BTreeMap<(Option<crate::grid::Block>, Option<String>), Group>),
}

#[allow(clippy::too_many_arguments)]
fn mesh_shapes_inner(
    grid: &Grid,
    palette: &Palette,
    registry: Option<&crate::registry::Registry>,
    shading: Shading,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
    smooth: bool,
    groups: &mut TupleGroups,
) {
    for (cell, shape) in grid.shaped_region(base, extent) {
        let at = [0, 1, 2].map(|a| (cell[a] - base[a]) as f32);
        for (id, faces) in cell_faces(grid, &shading, cell, shape) {
            let Some(look) = palette.get(id) else {
                continue;
            };
            let glow = (look.emission > 0.0).then_some(id);
            let color = shading.lit(look.color, cell);
            for face in faces.iter() {
                if let Some(e) = face.edge
                    && !smooth
                {
                    let next = [cell[0] + e[0], cell[1] + e[1], cell[2] + e[2]];
                    let axis = (0..3).find(|&a| e[a] != 0).unwrap_or(0);
                    // Water stops short of the cell's top, so it hides
                    // nothing of a shape beside it.
                    let water = shading.water.is_some_and(|w| w.is_fluid(grid.get(next)));
                    if (grid.is_full(next) && !water && shading.hides(id, grid.get(next)))
                        || carved_side_hides(grid, &shading, id, next, axis, -e[axis])
                    {
                        continue;
                    }
                }
                let mut uv = FaceUv::default();
                let group = match &mut *groups {
                    TupleGroups::Plain(groups) => groups.entry(glow).or_default(),
                    TupleGroups::Textured(groups) => {
                        let def = registry.and_then(|reg| reg.get(id));
                        let side = face_for_normal(face.normal);
                        let texture = def.and_then(|def| {
                            uv.surface = def.surface_uv;
                            let tile = def.texture_variation.as_ref().and_then(|v| {
                                uv.turn = shading.looks?.variation(id, cell, side)?;
                                v.tile(uv.turn)
                            });
                            tile.or_else(|| def.texture_face(side))
                        });
                        face_group(
                            groups,
                            palette,
                            def,
                            id,
                            texture,
                            shading.array,
                            face.points.len(),
                        )
                    }
                };
                group.push_face(&face.points, face.normal, color, at, voxel, uv);
            }
        }
    }
}

/// Each material a shaped cell draws and its faces. A carved cell draws its
/// host and every part from their subcells, each hiding only against what
/// it can't be seen through, so stone stays visible behind a glass insert.
fn cell_faces<'a>(
    grid: &'a Grid,
    shading: &Shading,
    cell: [i32; 3],
    shape: crate::grid::Shape,
) -> Vec<(crate::grid::Block, Cow<'a, [crate::shape::Face]>)> {
    let Some(contents) = grid
        .contents(cell)
        .filter(|_| shape == crate::grid::Shape::Carved)
    else {
        let block = grid.get(cell);
        let faces = &grid.geometry(block, shape).expect("resolved solid").faces;
        return vec![(block, Cow::Borrowed(faces))];
    };
    let host = grid.get(cell);
    let members: Vec<(crate::grid::Block, crate::subcell::Mask)> =
        std::iter::once((host, contents.host))
            .chain(contents.parts.iter().map(|part| (part.block, part.mask)))
            // Water held in the free room draws as its fluid, its top
            // flat on the subcells it fills.
            .chain(contents.water.map(|pool| (pool.family, pool.wet)))
            .collect();
    members
        .iter()
        .enumerate()
        .map(|(i, &(id, mask))| {
            let covers = members
                .iter()
                .enumerate()
                .filter(|&(j, &(other, _))| j != i && shading.hides(id, other))
                .fold(crate::subcell::Mask::EMPTY, |all, (_, &(_, m))| all.or(m));
            (id, Cow::Owned(crate::subcell::faces(&mask, &covers)))
        })
        .collect()
}

/// Whether the side of carved cell `cell` facing along `axis` (`sign` +1 or
/// -1) is covered all over by members that each hide `material`'s face, so
/// a neighbour pressed against it needn't draw that face. A hole or a
/// see-through part on that side leaves it showing.
fn carved_side_hides(
    grid: &Grid,
    shading: &Shading,
    material: crate::grid::Block,
    cell: [i32; 3],
    axis: usize,
    sign: i32,
) -> bool {
    use crate::subcell::N;
    let Some(contents) = grid.contents(cell) else {
        return false;
    };
    let host = shading.hides(material, grid.get(cell));
    let parts: Vec<bool> = contents
        .parts
        .iter()
        .map(|part| shading.hides(material, part.block))
        .collect();
    let layer = if sign > 0 { N - 1 } else { 0 };
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    (0..N).all(|a| {
        (0..N).all(|b| {
            let mut p = [0; 3];
            p[axis] = layer;
            p[u] = a;
            p[v] = b;
            if contents.host.get(p[0], p[1], p[2]) {
                return host;
            }
            contents
                .parts
                .iter()
                .zip(&parts)
                .find(|(part, _)| part.mask.get(p[0], p[1], p[2]))
                .is_some_and(|(_, &hides)| hides)
        })
    })
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub(crate) fn mesh_shapes_textured(
    grid: &Grid,
    palette: &Palette,
    registry: Option<&crate::registry::Registry>,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
    smooth: bool,
    groups: &mut BTreeMap<(Option<crate::grid::Block>, Option<String>), Group>,
) {
    mesh_shapes_inner(
        grid,
        palette,
        registry,
        Shading::default(),
        base,
        extent,
        voxel,
        smooth,
        &mut TupleGroups::Textured(groups),
    );
}

/// Custom mesh models from the registry draw over their cell's cube faces.
/// Shaped cells keep their shape path above; only whole cubes with a
/// `mesh` model land here.
#[allow(clippy::too_many_arguments)]
/// `cube` gives a cell's block where it draws as a whole cube, else air.
pub(crate) fn emit_custom_models(
    palette: &Palette,
    registry: &crate::registry::Registry,
    shading: Shading,
    base: [i32; 3],
    extent: [i32; 3],
    voxel: f32,
    cube: impl Fn([i32; 3]) -> crate::grid::Block,
    groups: &mut BTreeMap<(Option<crate::grid::Block>, Option<String>), Group>,
) {
    use crate::registry::BlockModel;
    for z in 0..extent[2] {
        for y in 0..extent[1] {
            for x in 0..extent[0] {
                let cell = [base[0] + x, base[1] + y, base[2] + z];
                let id = cube(cell);
                if id == 0 {
                    continue;
                }
                let (model, color, emission, texture) = match registry.get(id) {
                    Some(def) => match &def.model {
                        BlockModel::Mesh {
                            positions,
                            normals,
                            indices,
                            uvs,
                        } => (
                            Some((
                                positions.clone(),
                                normals.clone(),
                                indices.clone(),
                                uvs.clone(),
                            )),
                            palette.get(id).map(|m| m.color).unwrap_or([1.0; 3]),
                            palette.get(id).map(|m| m.emission).unwrap_or(0.0),
                            def.texture_face("all")
                                .or_else(|| def.texture_face("side"))
                                .map(str::to_string),
                        ),
                        _ => continue,
                    },
                    None => continue,
                };
                let Some((positions, normals, indices, uvs)) = model else {
                    continue;
                };
                // The cube faces stay underneath (they hide inside the custom
                // mesh when it fills the cell); custom tris draw over them.
                let _ = emission;
                let color = shading.lit_around(color, cell);
                let at = [x as f32, y as f32, z as f32];
                // An authored atlas can share its PNG with a repeating cube face.
                let key = texture.as_ref().map(|path| format!("\u{1}model/{path}"));
                let group = group_for(groups, palette, registry.get(id), id, key);
                group.texture = texture;
                let alpha = group.alpha.unwrap_or(1.0);
                let textured = group.texture.is_some();
                let base_index = group.positions.len() as u32 / 3;
                for (vi, (p, n)) in positions.iter().zip(normals.iter()).enumerate() {
                    group.positions.extend([
                        (at[0] + p[0]) * voxel,
                        (at[1] + p[1]) * voxel,
                        (at[2] + p[2]) * voxel,
                    ]);
                    group.normals.extend(*n);
                    group.colors.extend([color[0], color[1], color[2], alpha]);
                    if textured {
                        if let Some(uv) = uvs.get(vi) {
                            group.uvs.extend(*uv);
                        } else {
                            group.uvs.extend([p[0], p[1]]);
                        }
                    }
                }
                group.indices.extend(indices.iter().map(|i| base_index + i));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Shape;
    use crate::palette::{DIRT, GLOW, STONE};

    fn palette() -> Palette {
        Palette::new(&[], &[]).unwrap()
    }

    fn lit(groups: &BTreeMap<Option<crate::grid::Block>, Group>) -> usize {
        groups.get(&None).map_or(0, Group::triangles)
    }

    #[test]
    fn cached_halo_preserves_canonical_faces_and_shapes() {
        let mut grid = Grid::new([33, 25, 31]);
        grid.stream("hills", 42);
        grid.set_shaped([16, 12, 16], STONE, Shape::Slab);
        grid.set([15, 12, 16], GLOW);
        let palette = palette();
        for base in [[0; 3], [8; 3], [16; 3]] {
            let extent = [0, 1, 2].map(|a| (grid.size()[a] - base[a]).min(16));
            let mut reference = mesh_cubes_with(
                &palette,
                None,
                Shading::default(),
                base,
                extent,
                0.7,
                |cell| {
                    if grid.is_full(cell) {
                        grid.get(cell)
                    } else {
                        0
                    }
                },
                |_, _, _, _| false,
            );
            mesh_shapes_textured(
                &grid,
                &palette,
                None,
                base,
                extent,
                0.7,
                false,
                &mut reference,
            );
            assert_eq!(
                mesh_region_with(&grid, &palette, None, Shading::default(), base, extent, 0.7),
                reference
            );
        }
    }

    #[test]
    fn a_lone_cube_is_six_quads() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([4, 4, 4], STONE);
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0);
        assert_eq!(lit(&groups), 12);
        let group = &groups[&None];
        assert_eq!(group.positions.len() / 3, 24);
        assert_eq!(group.colors.len() / 4, 24);
    }

    #[test]
    fn touching_cubes_hide_their_shared_faces_and_merge_the_rest() {
        let mut grid = Grid::new([16, 16, 16]);
        for x in 2..6 {
            grid.set([x, 3, 3], STONE);
        }
        // A row of four is still a box: six merged quads.
        assert_eq!(lit(&mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0)), 12);
    }

    #[test]
    fn a_slab_is_a_half_height_box_that_stays_visible_over_a_cube() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set_shaped([4, 4, 4], STONE, Shape::Slab);
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0);
        assert_eq!(lit(&groups), 12);
        let ys: Vec<f32> = groups[&None].positions.chunks(3).map(|p| p[1]).collect();
        let (lo, hi) = (
            ys.iter().cloned().fold(f32::MAX, f32::min),
            ys.iter().cloned().fold(f32::MIN, f32::max),
        );
        assert_eq!((lo, hi), (4.0, 4.5));
        // The cube beside it draws every face (a slab is no wall), and the
        // slab's side against the cube is hidden: 6 + 5 faces.
        grid.set([5, 4, 4], STONE);
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0);
        assert_eq!(lit(&groups), 22);
    }

    #[test]
    fn a_post_has_its_sides_inset() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set_shaped([2, 2, 2], STONE, Shape::Post);
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 2.0);
        assert_eq!(lit(&groups), 12);
        let xs: Vec<f32> = groups[&None].positions.chunks(3).map(|p| p[0]).collect();
        assert!(xs.iter().all(|&x| x == 4.5 || x == 5.5), "{xs:?}");
        // A cube on top hides the post's top, but its own underside still
        // shows around the post: 5 + 6 faces.
        grid.set([2, 3, 2], STONE);
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0);
        assert_eq!(lit(&groups), 22);
    }

    #[test]
    fn stairs_and_ramps_mesh_with_normals_that_match_their_winding() {
        use crate::shape::Facing;
        for (shape, tris) in [
            (Shape::Stair(Facing::West), 22),
            (Shape::Ramp(Facing::North), 8),
        ] {
            let mut grid = Grid::new([16, 16, 16]);
            grid.set_shaped([3, 3, 3], STONE, shape);
            let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0);
            let g = &groups[&None];
            assert_eq!(g.triangles(), tris, "{shape:?}");
            for t in g.indices.chunks(3) {
                let p = |i: u32| {
                    let i = i as usize * 3;
                    [g.positions[i], g.positions[i + 1], g.positions[i + 2]]
                };
                let n = &g.normals[t[0] as usize * 3..t[0] as usize * 3 + 3];
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                let (u, v) = (
                    [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                    [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
                );
                let cross = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                assert!(
                    cross[0] * n[0] + cross[1] * n[1] + cross[2] * n[2] > 0.0,
                    "{shape:?}"
                );
            }
        }
    }

    #[test]
    fn a_flat_floor_is_a_few_triangles() {
        let mut grid = Grid::new([16, 16, 16]);
        for x in 0..16 {
            for z in 0..16 {
                grid.set([x, 0, z], STONE);
            }
        }
        assert_eq!(lit(&mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0)), 12);
    }

    #[test]
    fn different_materials_do_not_merge() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([1, 1, 1], STONE);
        grid.set([2, 1, 1], DIRT);
        // Two cubes side by side minus the shared faces: 5 + 5 quads.
        assert_eq!(lit(&mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0)), 20);
    }

    #[test]
    fn faces_across_a_chunk_boundary_follow_the_neighbour() {
        let mut grid = Grid::new([64, 16, 16]);
        grid.set([31, 2, 2], STONE);
        assert_eq!(lit(&mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0)), 12);
        grid.set([32, 2, 2], STONE);
        assert_eq!(lit(&mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0)), 10);
        assert_eq!(lit(&mesh_chunk(&grid, &palette(), [1, 0, 0], 1.0)), 10);
    }

    #[test]
    fn the_edge_of_the_world_shows_faces() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([0, 0, 0], STONE);
        assert_eq!(lit(&mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0)), 12);
    }

    #[test]
    fn glowing_materials_get_their_own_group() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([1, 1, 1], STONE);
        grid.set([3, 1, 1], GLOW);
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0);
        assert_eq!(groups.keys().collect::<Vec<_>>(), [&None, &Some(GLOW)]);
        assert_eq!(groups[&Some(GLOW)].triangles(), 12);
    }

    fn area(group: &Group) -> f32 {
        let at = |i: u32| {
            let i = i as usize * 3;
            [
                group.positions[i],
                group.positions[i + 1],
                group.positions[i + 2],
            ]
        };
        group
            .indices
            .chunks(3)
            .map(|tri| {
                let (a, b, c) = (at(tri[0]), at(tri[1]), at(tri[2]));
                let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let cross = [
                    ab[1] * ac[2] - ab[2] * ac[1],
                    ab[2] * ac[0] - ab[0] * ac[2],
                    ab[0] * ac[1] - ab[1] * ac[0],
                ];
                cross.iter().map(|c| c * c).sum::<f32>().sqrt() / 2.0
            })
            .sum()
    }

    #[test]
    fn a_carved_cell_shows_its_recess_and_a_flush_lamp_closes_it() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([5, 6, 7], STONE);
        let hole = crate::subcell::Mask::block([3, 6, 3], [5, 8, 5]);
        grid.carve([5, 6, 7], hole, None).unwrap();
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0);
        // The top keeps its area (the hole's floor makes up for its
        // mouth), and the hole adds four walls a quarter by a quarter.
        assert!((area(&groups[&None]) - 6.25).abs() < 1e-4);
        grid.place_part([5, 6, 7], GLOW, hole, None).unwrap();
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0);
        let stone = area(&groups[&None]);
        let lamp = area(&groups[&Some(GLOW)]);
        // Flush in its hole, the lamp shows only its top, and the walls
        // and floor behind it are gone.
        assert!((lamp - 0.0625).abs() < 1e-4, "{lamp}");
        assert!((stone - (6.0 - 0.0625)).abs() < 1e-4, "{stone}");
    }

    #[test]
    fn faces_pressed_against_a_covered_carved_side_are_hidden() {
        let top = crate::subcell::Mask::block([3, 6, 3], [5, 8, 5]);
        let total = |grid: &Grid| -> f32 {
            mesh_chunk(grid, &palette(), [0, 0, 0], 1.0)
                .values()
                .map(area)
                .sum()
        };
        // A plain cube beside a cell with a hole in its top: their shared
        // side is closed, so neither draws it.
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([5, 6, 7], STONE);
        grid.set([6, 6, 7], STONE);
        grid.carve([6, 6, 7], top, None).unwrap();
        assert!((total(&grid) - 10.25).abs() < 1e-4, "{}", total(&grid));
        // Two carved cells side by side hide their shared side too.
        grid.carve([5, 6, 7], top, None).unwrap();
        assert!((total(&grid) - 10.5).abs() < 1e-4, "{}", total(&grid));
        // A lamp flush in the side of a cell covers it like the stone did.
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([5, 6, 7], STONE);
        grid.set([6, 6, 7], STONE);
        let side = crate::subcell::Mask::block([0, 3, 3], [2, 5, 5]);
        grid.carve([6, 6, 7], side, None).unwrap();
        // Open, the cube's face shows through the hole, so it is drawn,
        // along with the hole's floor and four walls.
        let open = total(&grid);
        assert!((open - (10.0 + 1.0 + 0.3125)).abs() < 1e-4, "{open}");
        grid.place_part([6, 6, 7], GLOW, side, None).unwrap();
        assert!((total(&grid) - 10.0).abs() < 1e-4, "{}", total(&grid));
    }

    #[test]
    fn winding_agrees_with_the_normals() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([5, 6, 7], STONE);
        let groups = mesh_chunk(&grid, &palette(), [0, 0, 0], 2.0);
        let group = &groups[&None];
        let at = |i: u32| {
            let i = i as usize * 3;
            [
                group.positions[i],
                group.positions[i + 1],
                group.positions[i + 2],
            ]
        };
        for tri in group.indices.chunks(3) {
            let (a, b, c) = (at(tri[0]), at(tri[1]), at(tri[2]));
            let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
            let cross = [
                ab[1] * ac[2] - ab[2] * ac[1],
                ab[2] * ac[0] - ab[0] * ac[2],
                ab[0] * ac[1] - ab[1] * ac[0],
            ];
            let n = tri[0] as usize * 3;
            let normal = [group.normals[n], group.normals[n + 1], group.normals[n + 2]];
            let dot: f32 = cross.iter().zip(normal).map(|(c, n)| c * n).sum();
            assert!(dot > 0.0, "triangle {tri:?} faces the wrong way");
        }
        // The cube spans (10..12, 12..14, 14..16) at voxel size 2.
        let max = group.positions.iter().copied().fold(f32::MIN, f32::max);
        assert_eq!(max, 16.0);
    }

    #[test]
    fn an_empty_chunk_has_no_meshes() {
        let grid = Grid::new([16, 16, 16]);
        assert!(mesh_chunk(&grid, &palette(), [0, 0, 0], 1.0).is_empty());
        assert!(mesh_chunk(&grid, &palette(), [5, 5, 5], 1.0).is_empty());
    }

    #[test]
    fn see_through_blocks_get_their_own_layered_groups_and_show_what_is_behind() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([4, 4, 4], STONE);
        grid.set([5, 4, 4], 9);
        grid.set([6, 4, 4], 9);
        let reg = crate::registry::Registry::parse(&[
            r##"{"name":"glass","id":9,"color":"#ffffff","layer":"translucent"}"##.to_string(),
        ])
        .unwrap();
        let rules = crate::light::LightRules::new(&reg, &textured_palette());
        let shading = Shading {
            candidates: None,
            ambient: None,
            texture_seed: None,
            light: None,
            rules: Some(&rules),
            array: None,
            family: None,
            looks: None,
            sun: None,
            water: None,
            paint: None,
        };
        let groups = mesh_region_with(
            &grid,
            &textured_palette(),
            Some(&reg),
            shading,
            [0; 3],
            [16; 3],
            1.0,
        );
        let glass = &groups[&(Some(9), None)];
        assert_eq!(glass.layer, crate::registry::Layer::Translucent);
        assert!(glass.colors.chunks(4).all(|c| (c[3] - 0.6).abs() < 1e-6));
        // Two glass cells make one box, less the side the stone covers.
        assert_eq!(glass.indices.len() / 6, 5);
        // The stone face under the glass is drawn, so stone keeps all six.
        assert_eq!(groups[&(None, None)].indices.len() / 6, 6);

        grid.reshape([4, 4, 4], Shape::Slab);
        let groups = mesh_region_with(
            &grid,
            &textured_palette(),
            Some(&reg),
            shading,
            [0; 3],
            [16; 3],
            1.,
        );
        assert_eq!(
            groups[&(None, None)].indices.len() / 6,
            6,
            "the slab behind glass keeps its side"
        );
    }

    #[test]
    fn water_draws_to_its_level_and_steps_down_between_levels() {
        let reg = crate::water::tests::registry();
        let levels = crate::water::Levels::new(&reg);
        let colors: Vec<String> = (0..28).map(|_| "#3366cc".to_string()).collect();
        let palette = Palette::new(&colors, &[]).unwrap();
        let mut grid = Grid::new([16, 16, 16]);
        for x in 0..6 {
            grid.set([x, 0, 2], STONE);
        }
        grid.set([1, 1, 2], STONE);
        grid.set([2, 1, 2], 20);
        grid.set([3, 1, 2], 23);
        let shading = Shading {
            water: Some(&levels),
            ..Shading::default()
        };
        let groups = mesh_region_with(&grid, &palette, Some(&reg), shading, [0; 3], [16; 3], 1.0);
        let faces = |id| {
            let group = &groups[&(Some(id), None)];
            let at = |i: u32| {
                let i = i as usize * 3;
                [
                    group.positions[i],
                    group.positions[i + 1],
                    group.positions[i + 2],
                ]
            };
            let (mut area, mut top) = (0.0f32, f32::MIN);
            for tri in group.indices.chunks(3) {
                let (a, b, c) = (at(tri[0]), at(tri[1]), at(tri[2]));
                let ab = [0, 1, 2].map(|k| b[k] - a[k]);
                let ac = [0, 1, 2].map(|k| c[k] - a[k]);
                let cross = [
                    ab[1] * ac[2] - ab[2] * ac[1],
                    ab[2] * ac[0] - ab[0] * ac[2],
                    ab[0] * ac[1] - ab[1] * ac[0],
                ];
                let n = tri[0] as usize * 3;
                let normal = &group.normals[n..n + 3];
                assert!(
                    (0..3).map(|k| cross[k] * normal[k]).sum::<f32>() > 0.0,
                    "faces wind toward their normals"
                );
                area += (cross.iter().map(|v| v * v).sum::<f32>()).sqrt() / 2.0;
                if normal[1] == 1.0 {
                    top = top.max(a[1]);
                }
            }
            (area, top)
        };
        // The source: its top, two open sides and the strip above the lower
        // level beside it; the stone and the floor hide the rest.
        let (area, top) = faces(20);
        assert!((top - (1.0 + 8.0 / 9.0)).abs() < 1e-5, "{top}");
        assert!(
            (area - (1.0 + 2.0 * 8.0 / 9.0 + 3.0 / 9.0)).abs() < 1e-4,
            "{area}"
        );
        // Level 3: no side toward the higher source, three open sides.
        let (area, top) = faces(23);
        assert!((top - (1.0 + 5.0 / 9.0)).abs() < 1e-5, "{top}");
        assert!((area - (1.0 + 3.0 * 5.0 / 9.0)).abs() < 1e-4, "{area}");
        // The stone beside the water shows the face the water no longer covers.
        let stone = &groups[&(None, None)];
        assert!(
            stone
                .normals
                .chunks(3)
                .zip(stone.positions.chunks(3))
                .any(|(n, p)| n[0] == 1.0 && p[0] == 2.0 && p[1] > 1.0),
        );
        // Water stacked on water fills its cell, with no face between them.
        grid.set([2, 2, 2], 20);
        let groups = mesh_region_with(&grid, &palette, Some(&reg), shading, [0; 3], [16; 3], 1.0);
        let group = &groups[&(Some(20), None)];
        assert!(
            !group
                .positions
                .chunks(3)
                .zip(group.normals.chunks(3))
                .any(|(p, n)| n[1] != 0.0 && (p[1] - 2.0).abs() < 1e-5),
            "no top or bottom at the seam"
        );
    }

    #[test]
    fn array_faces_merge_tile_and_name_their_layer() {
        let mut grid = Grid::new([16, 16, 16]);
        for x in 2..6 {
            grid.set([x, 4, 4], 8);
        }
        let reg = textured_registry();
        let layers = reg.texture_layers();
        assert_eq!(layers, ["bottom.png", "side.png", "top.png"]);
        let shading = Shading {
            array: Some(&layers),
            family: None,
            water: None,
            ..Shading::default()
        };
        let groups = mesh_region_with(
            &grid,
            &textured_palette(),
            Some(&reg),
            shading,
            [0; 3],
            [16; 3],
            1.0,
        );
        assert_eq!(groups.len(), 1);
        let group = &groups[&(None, Some(ARRAY.to_string()))];
        // A 4x1x1 bar: six merged faces, the long ones tiling four times.
        assert_eq!(group.indices.len() / 6, 6);
        assert_eq!(group.layers.len(), group.positions.len() / 3);
        assert_eq!(group.uvs.iter().cloned().fold(0.0, f32::max), 4.0);
        let top = group.normals.chunks(3).position(|n| n[1] == 1.0).unwrap();
        assert_eq!(group.layers[top], 2);
    }

    #[test]
    fn seeded_uvs_are_independent_of_mesh_boundaries() {
        let reg = crate::registry::Registry::parse(&[
            r##"{"name":"stone","id":1,"textures":{"all":"stone.png"}}"##.into(),
        ])
        .unwrap();
        let layers = reg.texture_layers();
        let mesh = |x, width, seed| {
            let groups = mesh_cubes_with(
                &textured_palette(),
                Some(&reg),
                Shading {
                    array: Some(&layers),
                    texture_seed: Some(seed),
                    ..Default::default()
                },
                [x, 4, 0],
                [width, 1, 1],
                1.,
                |[_, y, _]| u16::from(y == 4),
                |_, _, _, _| false,
            );
            let group = &groups[&(None, Some(ARRAY.to_owned()))];
            let mut steps = Vec::new();
            for (i, p) in group.positions.chunks_exact(12).enumerate() {
                if group.normals[12 * i + 1] != 1. {
                    continue;
                }
                let uv = &group.uvs[8 * i..];
                let w = (p[6] - p[0]) as usize;
                let step = [(uv[6] - uv[0]) / w as f32, (uv[7] - uv[1]) / w as f32];
                assert_eq!(step[0].abs() + step[1].abs(), 1.);
                steps.extend(std::iter::repeat_n(step, w));
            }
            steps
        };
        let whole = mesh(16, 32, 78);
        assert_eq!(whole.len(), 32);
        assert_eq!(whole, [mesh(16, 16, 78), mesh(32, 16, 78)].concat());
        assert_ne!(whole, mesh(16, 32, 79));
        assert!(whole.windows(2).any(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn merged_faces_tile_once_per_cell_even_without_an_array() {
        let mut grid = Grid::new([16; 3]);
        for x in 2..6 {
            grid.set([x, 4, 4], 8);
        }
        let reg = textured_registry();
        let groups = mesh_region_with(
            &grid,
            &textured_palette(),
            Some(&reg),
            Shading::default(),
            [0; 3],
            [16; 3],
            0.05,
        );
        let top = &groups[&(None, Some("top.png".into()))];
        assert_eq!(top.indices.len(), 6);
        assert_eq!(top.uvs, [0., 0., 1., 0., 1., 4., 0., 4.]);
    }

    #[test]
    fn only_adjacent_cells_with_the_same_selected_art_merge() {
        use blockloom_plugin_sdk::json;
        let reg = crate::registry::Registry::parse(&[
            json!({"name":"rock","id":8,"textures":{"all":"rock"},
                "texture_variation":{"turns":true,"tiles":["a","b","c"]}})
            .to_string(),
        ])
        .unwrap();
        let looks = reg.looks_at(21);
        let mut top = Vec::new();
        let mut others = Vec::new();
        cube_quads(
            &textured_palette(),
            Shading {
                looks: Some(&looks),
                ..Default::default()
            },
            [-64, 5, -33],
            [128, 1, 1],
            |[x, y, z]| {
                if y == 5 && z == -33 && (-64..64).contains(&x) {
                    8
                } else {
                    0
                }
            },
            |_, _, _, _| false,
            |quad, _| {
                if (quad.axis, quad.sign) == (1, 1) {
                    top.push((quad.at[1], quad.size[1], quad.look));
                } else {
                    others.push(quad.look);
                }
            },
        );
        assert_eq!(others, [0; 5]);
        let mut keys = Vec::new();
        for (x, width, key) in top {
            assert_eq!(x as usize, keys.len());
            assert_ne!(keys.last(), Some(&key));
            keys.extend(std::iter::repeat_n(key, width as usize));
        }
        assert_eq!(
            keys,
            (-64..64)
                .map(|x| looks.variation(8, [x, 5, -33], "top").unwrap())
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn variation_stays_on_the_signed_cell_through_shapes_cuts_and_inserts() {
        use crate::subcell::Mask;
        use blockloom_plugin_sdk::json;
        let rule = json!({"faces":["top","side","bottom"],"turns":true,"tiles":["a","b","c"]});
        let reg = crate::registry::Registry::parse(&[
            json!({"name":"rock","id":8,"textures":{"all":"rock"},"texture_variation":rule})
                .to_string(),
            json!({"name":"inset","id":9,"textures":{"all":"inset"},"texture_variation":rule})
                .to_string(),
        ])
        .unwrap();
        let layers = reg.texture_layers();
        let looks = reg.looks_at(-1234);
        let mut visited = [false; 16];
        for x in -48..48 {
            let at = [x, -1, -32];
            let mut grid = Grid::with_bounds([-64, -32, -32], [128, 32, 32]);
            grid.set(at, 8);
            let key = looks.variation(8, at, "top").unwrap();
            visited[key as usize] = true;
            for mode in 0..3 {
                if mode == 1 {
                    let hole = Mask::block([1, 6, 2], [5, 8, 5]);
                    grid.carve(at, hole, None).unwrap();
                    grid.place_part(at, 9, Mask::block([1, 6, 2], [3, 8, 5]), None)
                        .unwrap();
                } else if mode == 2 {
                    assert!(grid.set_shaped(at, 8, Shape::Ramp(crate::shape::Facing::East)));
                }
                for array in [None, Some(layers.as_slice())] {
                    let groups = mesh_region_with(
                        &grid,
                        &textured_palette(),
                        Some(&reg),
                        Shading {
                            looks: Some(&looks),
                            array,
                            ..Default::default()
                        },
                        at,
                        [1; 3],
                        1.,
                    );
                    assert!(!groups.is_empty());
                    let mut seen = [false; 6];
                    let (mut insert, mut slope) = (false, false);
                    for g in groups.values() {
                        for tri in g.indices.chunks_exact(3) {
                            let mut phase = None;
                            for &vertex in tri {
                                let i = vertex as usize;
                                let n = std::array::from_fn(|j| g.normals[3 * i + j]);
                                slope |= n[1] > 0. && n[1] < 1.;
                                let axis = face_axis(n);
                                seen[axis * 2 + usize::from(n[axis] > 0.)] = true;
                                let path = array.map_or_else(
                                    || g.texture.as_deref().unwrap(),
                                    |layers| &layers[g.layers[i] as usize],
                                );
                                insert |= path == "inset";
                                match key >> 2 {
                                    0 => assert!(path == "rock" || mode == 1 && path == "inset"),
                                    index => assert_eq!(path, ["", "a", "b", "c"][index as usize]),
                                }
                                let [u, v] = [1, 2].map(|d| g.positions[3 * i + (axis + d) % 3]);
                                let want = match key & 3 {
                                    1 => [-v, u],
                                    2 => [-u, -v],
                                    3 => [v, -u],
                                    _ => [u, v],
                                };
                                let delta = [0, 1].map(|a| g.uvs[2 * i + a] - want[a]);
                                assert!(delta.iter().all(|d| d.fract() == 0.));
                                assert_eq!(
                                    *phase.get_or_insert(delta),
                                    delta,
                                    "{at:?} mode {mode}"
                                );
                            }
                        }
                    }
                    assert_eq!(slope, mode == 2);
                    assert_eq!(insert, mode == 1 && key >> 2 == 0);
                    if mode < 2 {
                        assert!(seen.into_iter().all(|drawn| drawn));
                    }
                }
            }
        }
        assert!(visited.into_iter().all(|v| v));
    }

    #[test]
    fn chips_parts_and_shapes_keep_the_cube_axes_and_texel_phase() {
        use crate::subcell::Mask;
        let mut grid = Grid::new([16; 3]);
        let cell = [4, 5, 6];
        grid.set(cell, 8);
        let hole = Mask::block([3, 6, 1], [5, 8, 4]);
        grid.carve(cell, hole, None).unwrap();
        grid.place_part(cell, 9, Mask::block([3, 6, 1], [4, 8, 4]), None)
            .unwrap();
        grid.set_shaped([7, 5, 6], 8, Shape::Slab);
        grid.set_shaped([9, 5, 6], 8, Shape::Ramp(crate::shape::Facing::East));
        let reg = crate::registry::Registry::parse(&[
            r#"{"name":"stone_tile","id":8,"textures":{"all":"wall.png"}}"#.into(),
            r#"{"name":"inset","id":9,"textures":{"all":"insert.png"}}"#.into(),
        ])
        .unwrap();
        let layers = reg.texture_layers();
        for voxel in [0.05, 0.7, 1., 2.] {
            for array in [None, Some(layers.as_slice())] {
                let groups = mesh_region_with(
                    &grid,
                    &textured_palette(),
                    Some(&reg),
                    Shading {
                        array,
                        ..Shading::default()
                    },
                    [0; 3],
                    [16; 3],
                    voxel,
                );
                let mut insert = false;
                for group in groups.values() {
                    let count = group.positions.len() / 3;
                    assert_eq!(group.uvs.len(), 2 * count);
                    assert_eq!(group.layers.len(), if array.is_some() { count } else { 0 });
                    for i in 0..count {
                        let n = &group.normals[3 * i..3 * i + 3];
                        let axis = if n[1] != 0. {
                            1
                        } else if n[0] != 0. {
                            0
                        } else {
                            2
                        };
                        let p = &group.positions[3 * i..3 * i + 3];
                        for a in 0..2 {
                            let coord = p[(axis + 1 + a) % 3] / voxel;
                            let uv = group.uvs[2 * i + a];
                            let offset = coord - uv;
                            assert!((offset - offset.round()).abs() < 1e-4);
                        }
                        if n[1] == 1. && (p[0] / voxel - 4.375).abs() < 1e-4 {
                            let path = array.map_or_else(
                                || group.texture.as_deref().unwrap(),
                                |paths| paths[group.layers[i] as usize].as_str(),
                            );
                            insert |= path == "insert.png";
                        }
                    }
                    for tri in group.indices.chunks_exact(3) {
                        let [a, b, c] = [0, 1, 2].map(|i| &group.uvs[2 * tri[i] as usize..][..2]);
                        assert_ne!((b[0] - a[0]) * (c[1] - a[1]), (c[0] - a[0]) * (b[1] - a[1]));
                    }
                }
                assert!(insert);
            }
        }
    }

    fn textured_registry() -> crate::registry::Registry {
        crate::registry::Registry::parse(&[
            r##"{"name":"sod","id":8,"textures":{"top":"top.png","side":"side.png","bottom":"bottom.png"}}"##
                .to_string(),
        ])
        .unwrap()
    }

    fn textured_palette() -> Palette {
        Palette::new(
            &[
                "#7d7f85", "#7a5434", "#4f9a3a", "#d9c88c", "#6b4a2b", "#2f7a30", "#ffb14a",
                "#6a7a5a", "#ffffff",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
            &[],
        )
        .unwrap()
    }

    #[test]
    fn faces_with_different_textures_never_merge() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([4, 4, 4], 8);
        let reg = textured_registry();
        let groups = mesh_region_with(
            &grid,
            &textured_palette(),
            Some(&reg),
            Shading::default(),
            [0, 0, 0],
            [16, 16, 16],
            1.0,
        );
        // Top, bottom and four sides: three textures, six quads.
        assert_eq!(groups.len(), 3);
        let mut quads = 0;
        for ((glow, texture), group) in &groups {
            assert_eq!(*glow, None);
            let texture = texture.as_deref().unwrap();
            assert!(["top.png", "side.png", "bottom.png"].contains(&texture));
            let verts = group.positions.len() / 3;
            assert_eq!(group.uvs.len(), verts * 2, "{texture}");
            assert_eq!(group.texture.as_deref(), Some(texture));
            assert!(group.uvs.iter().all(|v| (0.0..=1.0).contains(v)));
            quads += group.indices.len() / 6;
        }
        assert_eq!(quads, 6);
    }

    #[test]
    fn an_untextured_block_stays_in_the_plain_group() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([4, 4, 4], STONE);
        grid.set([8, 4, 4], 8);
        let reg = textured_registry();
        let groups = mesh_region_with(
            &grid,
            &textured_palette(),
            Some(&reg),
            Shading::default(),
            [0, 0, 0],
            [16, 16, 16],
            1.0,
        );
        assert!(groups.contains_key(&(None, None)));
        assert!(groups[&(None, None)].uvs.is_empty());
        assert_eq!(groups.len(), 4);
    }

    #[test]
    fn custom_models_draw_their_own_uvs() {
        let mut grid = Grid::new([16, 16, 16]);
        grid.set([4, 4, 4], 9);
        let reg = crate::registry::Registry::parse(&[
            r##"{"name":"frame","id":9,"textures":{"all":"frame.png"},"model":{"kind":"mesh","positions":[0,0,0, 1,0,0, 0,1,0],"uvs":[0,0, 1,0, 0,1]}}"##
                .to_string(),
        ])
        .unwrap();
        let groups = mesh_region_with(
            &grid,
            &textured_palette(),
            Some(&reg),
            Shading::default(),
            [0, 0, 0],
            [16, 16, 16],
            1.0,
        );
        let cube = &groups[&(None, Some("frame.png".into()))];
        assert!(cube.tile_texture);
        assert_eq!(cube.indices.len(), 36);
        let group = groups.values().find(|g| !g.tile_texture).unwrap();
        assert_eq!(group.texture.as_deref(), Some("frame.png"));
        assert_eq!(group.indices.len(), 3);
        assert_eq!(group.uvs.len(), group.positions.len() / 3 * 2);
        assert_eq!(
            &group.uvs[group.uvs.len() - 6..],
            &[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]
        );
    }

    fn panes(connect: &str, faces: &str) -> crate::registry::Registry {
        let tiles: Vec<String> = (0..16).map(|i| format!("\"p{i}.png\"")).collect();
        crate::registry::Registry::parse(&[format!(
            r##"{{"name":"pane","id":9,"color":"#ffffff","appearance":{{"connect":"{connect}","faces":{faces},"tiles":[{}]}}}}"##,
            tiles.join(",")
        )])
        .unwrap()
    }

    /// The tile each +z face of block 9 drew, by its world cell's x and y.
    fn front_tiles(
        groups: &BTreeMap<(Option<crate::grid::Block>, Option<String>), Group>,
        layers: &[String],
        base: [i32; 3],
    ) -> BTreeMap<(i32, i32), u8> {
        let mut tiles = BTreeMap::new();
        for ((_, texture), group) in groups {
            if texture.as_deref() != Some(ARRAY) {
                continue;
            }
            for quad in 0..group.positions.len() / 12 {
                let p = &group.positions[quad * 12..quad * 12 + 12];
                if group.normals[quad * 12 + 2] <= 0.0 {
                    continue;
                }
                let x = (0..4).map(|k| p[k * 3]).fold(f32::MAX, f32::min) as i32;
                let y = (0..4).map(|k| p[k * 3 + 1]).fold(f32::MAX, f32::min) as i32;
                let name = &layers[group.layers[quad * 4] as usize];
                let mask = name[1..name.len() - 4].parse().unwrap();
                tiles.insert((x + base[0], y + base[1]), mask);
            }
        }
        tiles
    }

    fn window(
        reg: &crate::registry::Registry,
        grid: &Grid,
        base: [i32; 3],
        extent: [i32; 3],
    ) -> BTreeMap<(i32, i32), u8> {
        let layers = reg.texture_layers();
        let looks = reg.looks();
        let shading = Shading {
            array: Some(&layers),
            looks: Some(&looks),
            ..Shading::default()
        };
        let groups = mesh_region_with(
            grid,
            &textured_palette(),
            Some(reg),
            shading,
            base,
            extent,
            1.0,
        );
        front_tiles(&groups, &layers, base)
    }

    #[test]
    fn a_window_picks_each_pane_tile_from_its_neighbours() {
        let reg = panes("same", "null");
        let mut grid = Grid::new([16, 16, 16]);
        for x in 4..7 {
            for y in 4..7 {
                grid.set([x, y, 4], 9);
            }
        }
        grid.set([7, 5, 4], STONE);
        let tiles = window(&reg, &grid, [0; 3], [16; 3]);
        // Reference: bit 1 +x, 2 -x, 4 +y, 8 -y where a pane sits beside.
        let mut expected = BTreeMap::new();
        for x in 4..7 {
            for y in 4..7 {
                let pane =
                    |dx: i32, dy: i32| (4..7).contains(&(x + dx)) && (4..7).contains(&(y + dy));
                let mask = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .enumerate()
                    .filter(|(_, d)| pane(d.0, d.1))
                    .fold(0, |m, (bit, _)| m | 1 << bit);
                expected.insert((x, y), mask);
            }
        }
        assert_eq!(tiles, expected);
        // Split across two regions, the faces read the same tiles.
        let mut split = window(&reg, &grid, [0; 3], [5, 16, 16]);
        split.extend(window(&reg, &grid, [5, 0, 0], [11, 16, 16]));
        assert_eq!(split, expected);
    }

    #[test]
    fn open_looks_mark_exposed_edges_and_skip_faces_they_do_not_cover() {
        let reg = panes("open", r#"["side"]"#);
        let mut grid = Grid::new([16, 16, 16]);
        for x in 4..7 {
            for y in 4..7 {
                grid.set([x, y, 4], 9);
            }
        }
        let tiles = window(&reg, &grid, [0; 3], [16; 3]);
        assert_eq!(tiles[&(5, 5)], 0);
        assert_eq!(tiles[&(4, 6)], 2 | 4);
        assert_eq!(tiles[&(6, 4)], 1 | 8);
        // Tops are not covered, so they draw the plain look.
        let layers = reg.texture_layers();
        let looks = reg.looks();
        let shading = Shading {
            array: Some(&layers),
            looks: Some(&looks),
            ..Shading::default()
        };
        let groups = mesh_region_with(
            &grid,
            &textured_palette(),
            Some(&reg),
            shading,
            [0; 3],
            [16; 3],
            1.0,
        );
        let array = groups
            .iter()
            .find(|((_, t), _)| t.as_deref() == Some(ARRAY))
            .unwrap()
            .1;
        assert!(array.normals.chunks(3).all(|n| n[1] == 0.0));
    }
}
