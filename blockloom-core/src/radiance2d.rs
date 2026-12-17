//! 2D radiance cascades: one bounce of colored light off walls, so a lamp
//! behind a corner still tints the far side of the room.
//!
//! The world near the camera is cut into square cells on a fixed world
//! lattice. Solid tiles and shadow-casting sprites fill cells (any overlap
//! counts, so a wall thinner than a cell still blocks). Each face of a solid
//! cell glows with the direct light falling on it times the wall's color.
//! Probes then gather that glow in cascades: level 0 has a probe per cell and
//! 4 short rays, every level above has a quarter of the probes, four times
//! the directions and rays four times as long, and the levels merge from the
//! top down. The result is one RGB value per cell that the shader and
//! `light level at` sample the same way.

use crate::light2d::Occluder;
use serde::{Deserialize, Serialize};
use std::f32::consts::{SQRT_2, TAU};

/// Cells a side, at most; a bigger view gets bigger cells.
pub const MAX_CELLS: usize = 128;
/// Levels at most. Six reach about 1365 cells from a probe.
pub const MAX_LEVELS: usize = 6;

/// Something that blocks light and bounces it back in its own color.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Surface {
    pub occluder: Occluder,
    /// Linear diffuse color.
    pub albedo: [f32; 3],
}

/// The cells the cascades run over.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lattice {
    /// World position of the lower left corner of cell (0, 0).
    pub origin: [f32; 2],
    /// World units a cell.
    pub cell: f32,
    pub width: usize,
    pub height: usize,
    pub levels: usize,
}

impl Lattice {
    /// Cells covering `center` plus or minus `half`, starting at `cell` world
    /// units and doubling until the view fits in [`MAX_CELLS`]. The corner
    /// snaps to the top level's probe spacing, so panning the camera never
    /// shifts a probe.
    pub fn around(center: [f32; 2], half: [f32; 2], cell: f32) -> Self {
        Self::around_within(center, half, cell, MAX_CELLS)
    }

    /// [`Lattice::around`] with room for `max_cells` a side, for a pass that
    /// can afford more than the processor's.
    pub fn around_within(center: [f32; 2], half: [f32; 2], cell: f32, max_cells: usize) -> Self {
        let max_cells = max_cells.max(16);
        let half = [half[0].abs().max(1.0), half[1].abs().max(1.0)];
        let mut cell = if cell.is_finite() { cell.max(1.0) } else { 8.0 };
        while 2.0 * half[0].max(half[1]) / cell > (max_cells - 8) as f32 && cell < 1.0e6 {
            cell *= 2.0;
        }
        let span = 2.0 * (half[0] * half[0] + half[1] * half[1]).sqrt() / cell;
        let levels = levels_for(span);
        let snap = cell * (1usize << (levels - 1)) as f32;
        let lo = [
            ((center[0] - half[0]) / snap).floor() * snap,
            ((center[1] - half[1]) / snap).floor() * snap,
        ];
        let hi = [
            ((center[0] + half[0]) / snap).ceil() * snap,
            ((center[1] + half[1]) / snap).ceil() * snap,
        ];
        let steps = 1usize << (levels - 1);
        let side = |a: f32, b: f32| {
            let n = ((b - a) / cell).round().max(steps as f32) as usize;
            n.div_ceil(steps) * steps
        };
        Self {
            origin: lo,
            cell,
            width: side(lo[0], hi[0]),
            height: side(lo[1], hi[1]),
            levels,
        }
    }

    fn cells(&self) -> usize {
        self.width * self.height
    }

    /// A world point in cell units from the origin.
    fn to_grid(self, p: [f32; 2]) -> [f32; 2] {
        [
            (p[0] - self.origin[0]) / self.cell,
            (p[1] - self.origin[1]) / self.cell,
        ]
    }

    fn center(&self, x: usize, y: usize) -> [f32; 2] {
        [
            self.origin[0] + (x as f32 + 0.5) * self.cell,
            self.origin[1] + (y as f32 + 0.5) * self.cell,
        ]
    }
}

/// Levels whose last interval reaches `span` cells.
fn levels_for(span: f32) -> usize {
    (1..=MAX_LEVELS)
        .find(|&n| interval_start(n) >= span)
        .unwrap_or(MAX_LEVELS)
}

/// Where level `i`'s rays begin, in cells: 0, 1, 5, 21, ...
pub fn interval_start(i: usize) -> f32 {
    ((4u64.pow(i as u32) - 1) / 3) as f32
}

/// The bounced light, one value per cell centre.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IndirectField {
    pub origin: [f32; 2],
    pub cell: f32,
    pub width: usize,
    pub height: usize,
    /// Row by row from the bottom, linear RGB.
    pub data: Vec<[f32; 3]>,
}

impl IndirectField {
    /// Bilinear between cell centres, clamped at the edge and nothing
    /// outside. A GPU sampler with linear filtering and clamp-to-edge reads
    /// the same.
    pub fn sample(&self, p: [f32; 2]) -> [f32; 3] {
        if self.width == 0 || self.height == 0 || self.cell <= 0.0 {
            return [0.0; 3];
        }
        let gx = (p[0] - self.origin[0]) / self.cell;
        let gy = (p[1] - self.origin[1]) / self.cell;
        if !(0.0..=self.width as f32).contains(&gx) || !(0.0..=self.height as f32).contains(&gy) {
            return [0.0; 3];
        }
        let (fx, fy) = (gx - 0.5, gy - 0.5);
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let at = |x: f32, y: f32| {
            let x = (x as i64).clamp(0, self.width as i64 - 1) as usize;
            let y = (y as i64).clamp(0, self.height as i64 - 1) as usize;
            self.data[y * self.width + x]
        };
        let (a, b, c, d) = (
            at(x0, y0),
            at(x0 + 1.0, y0),
            at(x0, y0 + 1.0),
            at(x0 + 1.0, y0 + 1.0),
        );
        let mut out = [0.0; 3];
        for k in 0..3 {
            let bottom = a[k] + (b[k] - a[k]) * tx;
            let top = c[k] + (d[k] - c[k]) * tx;
            out[k] = bottom + (top - bottom) * ty;
        }
        out
    }

    /// The field as half floats, RGBA row by row from the bottom row up, for
    /// a texture.
    pub fn rgba16(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.data.len() * 8);
        for c in &self.data {
            for v in [c[0], c[1], c[2], 1.0] {
                out.extend_from_slice(&half::f16::from_f32(v).to_le_bytes());
            }
        }
        out
    }
}

/// The solid cells and what each face gives back.
struct Scene {
    lattice: Lattice,
    solid: Vec<bool>,
    /// Per solid cell: light leaving its west, east, south and north faces.
    faces: Vec<[[f32; 3]; 4]>,
    /// Per cell: distance in cells from its centre to the nearest solid
    /// cell's centre.
    distance: Vec<f32>,
}

/// Direct light samples along a face.
const FACE_SAMPLES: usize = 16;
/// How far in front of a face its samples sit, in cells.
const FACE_INSET: f32 = 0.25;
/// How close two crossings are, per cell travelled, to count as one corner.
const TIE: f32 = 1.0e-5;

/// Neighbours in face order: west, east, south, north.
const NEIGHBOURS: [(i64, i64); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

impl Scene {
    fn build(
        lattice: Lattice,
        surfaces: &[Surface],
        direct: &dyn Fn([f32; 2]) -> [f32; 3],
    ) -> Self {
        let n = lattice.cells();
        let mut solid = vec![false; n];
        let mut albedo = vec![[0.0f32; 3]; n];
        for surface in surfaces {
            rasterize(&lattice, &surface.occluder, |i| {
                solid[i] = true;
                albedo[i] = surface.albedo;
            });
        }
        let (w, h) = (lattice.width as i64, lattice.height as i64);
        let open = |x: i64, y: i64| {
            (0..w).contains(&x) && (0..h).contains(&y) && !solid[(y * w + x) as usize]
        };
        // Each lit face glows with the mean of the direct light just in
        // front of it, sampled along its length so a shadow edge sweeping
        // across it fades the glow instead of switching it.
        let mut faces = vec![[[0.0f32; 3]; 4]; n];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if !solid[i] || albedo[i] == [0.0; 3] {
                    continue;
                }
                let middle = lattice.center(x as usize, y as usize);
                for (face, (dx, dy)) in NEIGHBOURS.iter().enumerate() {
                    if !open(x + dx, y + dy) {
                        continue;
                    }
                    let (dx, dy) = (*dx as f32, *dy as f32);
                    let out = 0.5 + FACE_INSET;
                    let mut sum = [0.0f32; 3];
                    for k in 0..FACE_SAMPLES {
                        let along = (k as f32 + 0.5) / FACE_SAMPLES as f32 - 0.5;
                        let p = [
                            middle[0] + (dx * out - dy * along) * lattice.cell,
                            middle[1] + (dy * out + dx * along) * lattice.cell,
                        ];
                        let c = direct(p);
                        for k in 0..3 {
                            sum[k] += c[k];
                        }
                    }
                    let k = 1.0 / FACE_SAMPLES as f32;
                    faces[i][face] = [
                        sum[0] * k * albedo[i][0],
                        sum[1] * k * albedo[i][1],
                        sum[2] * k * albedo[i][2],
                    ];
                }
            }
        }
        let distance = distance_field(&solid, lattice.width, lattice.height);
        Self {
            lattice,
            solid,
            faces,
            distance,
        }
    }

    fn is_solid(&self, x: i64, y: i64) -> bool {
        self.solid[(y * self.lattice.width as i64 + x) as usize]
    }

    fn inside(&self, x: i64, y: i64) -> bool {
        (0..self.lattice.width as i64).contains(&x) && (0..self.lattice.height as i64).contains(&y)
    }

    /// Radiance and transmittance along `dir` from `t0` to `t1` cells past
    /// `from` (grid units). A ray starting in a solid cell is blocked there,
    /// unless `leave_start`, which lets a probe inside a wall see out of it.
    fn trace(
        &self,
        from: [f32; 2],
        dir: [f32; 2],
        t0: f32,
        t1: f32,
        leave_start: bool,
    ) -> [f32; 4] {
        const CLEAR: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
        let (w, h) = (self.lattice.width as f32, self.lattice.height as f32);
        // Clip to the grid; outside is open and dark.
        let mut lo = t0;
        let mut hi = t1;
        for axis in 0..2 {
            let size = if axis == 0 { w } else { h };
            if dir[axis].abs() < 1e-9 {
                if !(0.0..size).contains(&from[axis]) {
                    return CLEAR;
                }
                continue;
            }
            let a = (0.0 - from[axis]) / dir[axis];
            let b = (size - from[axis]) / dir[axis];
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
        }
        if lo >= hi {
            return CLEAR;
        }
        let start_inside = lo <= t0;
        let mut t = lo;
        let at = |t: f32| [from[0] + dir[0] * t, from[1] + dir[1] * t];
        let cell_of = |p: [f32; 2]| {
            (
                (p[0].floor() as i64).clamp(0, self.lattice.width as i64 - 1),
                (p[1].floor() as i64).clamp(0, self.lattice.height as i64 - 1),
            )
        };
        let (mut cx, mut cy) = cell_of(at(t + 1e-4));
        if self.is_solid(cx, cy) && !(leave_start && start_inside) {
            return [0.0; 4];
        }
        let mut skipping_start = self.is_solid(cx, cy);
        let step = [dir[0].signum() as i64, dir[1].signum() as i64];
        loop {
            // Jump through open space by the distance field: never far enough
            // to pass a solid cell's box.
            if !skipping_start {
                let d = self.distance[(cy * self.lattice.width as i64 + cx) as usize];
                let jump = d - SQRT_2;
                if jump > 1.0 {
                    t += jump;
                    if t >= hi {
                        return CLEAR;
                    }
                    (cx, cy) = cell_of(at(t));
                    continue;
                }
            }
            let p = at(t);
            let next = |axis: usize, c: i64| {
                if dir[axis] == 0.0 {
                    return f32::INFINITY;
                }
                let edge = if step[axis] > 0 { c + 1 } else { c } as f32;
                t + ((edge - p[axis]) / dir[axis]).max(0.0)
            };
            let (nx, ny) = (next(0, cx), next(1, cy));
            // A ray through a cell corner, within rounding: it hits a wall on
            // either side rather than slipping between them, so which way
            // the tie falls never hangs on the last bit of a sum.
            let take_x = if (nx - ny).abs() <= TIE * t.max(1.0) {
                let solid = |x: i64, y: i64| self.inside(x, y) && self.is_solid(x, y);
                solid(cx + step[0], cy) || !solid(cx, cy + step[1])
            } else {
                nx <= ny
            };
            let face = if take_x {
                t = nx;
                cx += step[0];
                if step[0] > 0 { 0 } else { 1 }
            } else {
                t = ny;
                cy += step[1];
                if step[1] > 0 { 2 } else { 3 }
            };
            if t >= hi || !self.inside(cx, cy) {
                return CLEAR;
            }
            skipping_start = false;
            if self.is_solid(cx, cy) {
                let c = self.faces[(cy * self.lattice.width as i64 + cx) as usize][face];
                return [c[0], c[1], c[2], 0.0];
            }
        }
    }
}

/// Marks the cells whose centres a shape covers, so a wall stops where it
/// really stops and a doorway keeps its width. A shape thinner than a cell
/// is widened across its thin side just enough that a ray can't slip
/// between two cells that only meet at a corner, and a shape that covers
/// no centre at all still takes the cell it sits in.
fn rasterize(lattice: &Lattice, occluder: &Occluder, mut mark: impl FnMut(usize)) {
    let h = lattice.cell * 0.5;
    // Half-widths along the shape's own axes, and its axes.
    let (center, reach, u, v, round) = match *occluder {
        Occluder::Circle { center, radius } => {
            let r = radius.max(h);
            (center, [r, r], [1.0, 0.0], [0.0, 1.0], true)
        }
        Occluder::Box {
            center,
            half,
            angle,
        } => {
            let (s, c) = angle.sin_cos();
            let (u, v) = ([c, s], [-s, c]);
            let across = |n: [f32; 2]| h * (n[0].abs() + n[1].abs());
            (
                center,
                [half[0].max(across(u)), half[1].max(across(v))],
                u,
                v,
                false,
            )
        }
    };
    let ex = reach[0] * u[0].abs() + reach[1] * v[0].abs();
    let ey = reach[0] * u[1].abs() + reach[1] * v[1].abs();
    let g0 = lattice.to_grid([center[0] - ex, center[1] - ey]);
    let g1 = lattice.to_grid([center[0] + ex, center[1] + ey]);
    let x0 = (g0[0].floor() as i64).max(0);
    let y0 = (g0[1].floor() as i64).max(0);
    let x1 = (g1[0].floor() as i64).min(lattice.width as i64 - 1);
    let y1 = (g1[1].floor() as i64).min(lattice.height as i64 - 1);
    // Half open, so an edge on a centre goes to one side only.
    let within = |t: f32, r: f32| -r <= t && t < r;
    let mut any = false;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let c = lattice.center(x as usize, y as usize);
            let d = [c[0] - center[0], c[1] - center[1]];
            let hit = if round {
                d[0] * d[0] + d[1] * d[1] < reach[0] * reach[0]
            } else {
                within(d[0] * u[0] + d[1] * u[1], reach[0])
                    && within(d[0] * v[0] + d[1] * v[1], reach[1])
            };
            if hit {
                mark(y as usize * lattice.width + x as usize);
                any = true;
            }
        }
    }
    if !any {
        let g = lattice.to_grid(center);
        let (x, y) = (g[0].floor() as i64, g[1].floor() as i64);
        if (0..lattice.width as i64).contains(&x) && (0..lattice.height as i64).contains(&y) {
            mark(y as usize * lattice.width + x as usize);
        }
    }
}

/// Euclidean distance from each cell centre to the nearest solid one, in
/// cells (Felzenszwalb and Huttenlocher's two-pass transform).
fn distance_field(solid: &[bool], w: usize, h: usize) -> Vec<f32> {
    const FAR: f64 = 1.0e12;
    let mut grid: Vec<f64> = solid.iter().map(|s| if *s { 0.0 } else { FAR }).collect();
    let mut line = Vec::new();
    for y in 0..h {
        line.clear();
        line.extend_from_slice(&grid[y * w..(y + 1) * w]);
        grid[y * w..(y + 1) * w].copy_from_slice(&edt_1d(&line));
    }
    for x in 0..w {
        line.clear();
        line.extend((0..h).map(|y| grid[y * w + x]));
        for (y, v) in edt_1d(&line).into_iter().enumerate() {
            grid[y * w + x] = v;
        }
    }
    grid.into_iter().map(|d| d.min(FAR).sqrt() as f32).collect()
}

/// Squared distance along one line: the lower envelope of parabolas.
fn edt_1d(f: &[f64]) -> Vec<f64> {
    let n = f.len();
    if n == 0 {
        return Vec::new();
    }
    let mut v = vec![0usize; n];
    let mut z = vec![0.0f64; n + 1];
    let mut k = 0usize;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    let cross = |q: usize, p: usize| {
        let (qf, pf) = (q as f64, p as f64);
        ((f[q] + qf * qf) - (f[p] + pf * pf)) / (2.0 * (qf - pf))
    };
    for q in 1..n {
        let mut s = cross(q, v[k]);
        while s <= z[k] {
            k -= 1;
            s = cross(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }
    k = 0;
    (0..n)
        .map(|q| {
            while z[k + 1] < q as f64 {
                k += 1;
            }
            let d = q as f64 - v[k] as f64;
            d * d + f[v[k]]
        })
        .collect()
}

/// One cascade level: probes every `spacing` cells, `dirs` directions each.
struct Level {
    spacing: usize,
    cols: usize,
    rows: usize,
    dirs: usize,
    /// RGB and transmittance per probe and direction.
    rays: Vec<[f32; 4]>,
}

impl Level {
    /// A probe's centre in cells.
    fn probe(&self, x: usize, y: usize) -> [f32; 2] {
        [
            (x as f32 + 0.5) * self.spacing as f32,
            (y as f32 + 0.5) * self.spacing as f32,
        ]
    }
}

/// Direction `a` of `n`, offset half a step so none lies on an axis. The
/// graphics card reads these from a table rather than working them out, so a
/// ray through a cell corner breaks the tie the same way on both.
pub fn direction(a: usize, n: usize) -> [f32; 2] {
    let angle = (a as f32 + 0.5) / n as f32 * TAU;
    [angle.cos(), angle.sin()]
}

/// Runs `row` for each of `rows` rows, spread over the machine's cores, and
/// joins the results in row order, so the answer never depends on how the
/// work was split.
fn by_rows<T: Send>(rows: usize, row: impl Fn(usize) -> Vec<T> + Sync) -> Vec<T> {
    #[cfg(not(target_arch = "wasm32"))]
    let threads = std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(rows.div_ceil(2))
        .max(1);
    #[cfg(target_arch = "wasm32")]
    let threads = 1;
    if threads == 1 {
        return (0..rows).flat_map(&row).collect();
    }
    let chunk = rows.div_ceil(threads);
    let row = &row;
    std::thread::scope(|scope| {
        let parts: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    (t * chunk..((t + 1) * chunk).min(rows))
                        .flat_map(row)
                        .collect::<Vec<T>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|part| part.join().expect("a bounce worker panicked"))
            .collect()
    })
}

/// The bounced light over `lattice`: `direct` is the light (lamps, no
/// ambient) arriving at a point, and `strength` scales the result.
pub fn indirect(
    lattice: Lattice,
    surfaces: &[Surface],
    direct: &dyn Fn([f32; 2]) -> [f32; 3],
    strength: f32,
) -> IndirectField {
    let scene = Scene::build(lattice, surfaces, direct);
    let mut levels: Vec<Level> = (0..lattice.levels)
        .map(|i| {
            let spacing = 1usize << i;
            Level {
                spacing,
                cols: lattice.width / spacing,
                rows: lattice.height / spacing,
                dirs: 4usize << (2 * i),
                rays: Vec::new(),
            }
        })
        .collect();

    // The top level traces its own intervals.
    let top = levels.len() - 1;
    {
        let level = &levels[top];
        let (t0, t1) = (interval_start(top), interval_start(top + 1));
        let rays = by_rows(level.rows, |py| {
            let mut row = Vec::with_capacity(level.cols * level.dirs);
            for px in 0..level.cols {
                let from = level.probe(px, py);
                for a in 0..level.dirs {
                    let dir = direction(a, level.dirs);
                    row.push(scene.trace(from, dir, t0, t1, top == 0));
                }
            }
            row
        });
        levels[top].rays = rays;
    }

    // Each lower level, from the top down: an interval runs from its probe
    // to where each of the four nearest probes above starts its own, so a
    // wall between the two blocks what lies past it (the bilinear fix), and
    // carries on with that probe's light averaged over the four directions
    // that split this one.
    for i in (0..top).rev() {
        let (lower, upper) = (&levels[i], &levels[i + 1]);
        let (t0, t1) = (interval_start(i), interval_start(i + 1));
        let rays = by_rows(lower.rows, |py| {
            let mut row = Vec::with_capacity(lower.cols * lower.dirs);
            for px in 0..lower.cols {
                let pos = lower.probe(px, py);
                let ux = pos[0] / upper.spacing as f32 - 0.5;
                let uy = pos[1] / upper.spacing as f32 - 0.5;
                let (x0, y0) = (ux.floor(), uy.floor());
                let (tx, ty) = (ux - x0, uy - y0);
                let corners = [
                    (x0, y0, (1.0 - tx) * (1.0 - ty)),
                    (x0 + 1.0, y0, tx * (1.0 - ty)),
                    (x0, y0 + 1.0, (1.0 - tx) * ty),
                    (x0 + 1.0, y0 + 1.0, tx * ty),
                ];
                for a in 0..lower.dirs {
                    let dir = direction(a, lower.dirs);
                    let start = [pos[0] + dir[0] * t0, pos[1] + dir[1] * t0];
                    let mut merged = [0.0f32; 4];
                    for &(cx, cy, weight) in &corners {
                        if weight <= 0.0 {
                            continue;
                        }
                        let cx = (cx as i64).clamp(0, upper.cols as i64 - 1) as usize;
                        let cy = (cy as i64).clamp(0, upper.rows as i64 - 1) as usize;
                        let q = upper.probe(cx, cy);
                        let end = [q[0] + dir[0] * t1, q[1] + dir[1] * t1];
                        let (sx, sy) = (end[0] - start[0], end[1] - start[1]);
                        let length = (sx * sx + sy * sy).sqrt();
                        let ray = if length > 1e-6 {
                            scene.trace(start, [sx / length, sy / length], 0.0, length, i == 0)
                        } else {
                            [0.0, 0.0, 0.0, 1.0]
                        };
                        let mut far = [0.0f32; 4];
                        let base = (cy * upper.cols + cx) * upper.dirs + a * 4;
                        for child in &upper.rays[base..base + 4] {
                            for k in 0..4 {
                                far[k] += child[k] * 0.25;
                            }
                        }
                        for k in 0..3 {
                            merged[k] += weight * (ray[k] + ray[3] * far[k]);
                        }
                        merged[3] += weight * ray[3] * far[3];
                    }
                    row.push(merged);
                }
            }
            row
        });
        levels[i].rays = rays;
    }

    let base = &levels[0];
    let mut data = Vec::with_capacity(lattice.cells());
    for y in 0..lattice.height {
        for x in 0..lattice.width {
            let rays = &base.rays[(y * base.cols + x) * base.dirs..][..base.dirs];
            let mut sum = [0.0f32; 3];
            for ray in rays {
                for k in 0..3 {
                    sum[k] += ray[k];
                }
            }
            let k = strength / base.dirs as f32;
            data.push([sum[0] * k, sum[1] * k, sum[2] * k]);
        }
    }
    IndirectField {
        origin: lattice.origin,
        cell: lattice.cell,
        width: lattice.width,
        height: lattice.height,
        data,
    }
}

/// The lattice's cells as a graphics card pass reads them: four values per
/// cell, the light leaving its west, east, south and north faces, with the
/// first face's alpha 1 for a wall and the second's the distance in cells to
/// the nearest wall.
pub fn pack(
    lattice: Lattice,
    surfaces: &[Surface],
    direct: &dyn Fn([f32; 2]) -> [f32; 3],
) -> Vec<[f32; 4]> {
    let scene = Scene::build(lattice, surfaces, direct);
    let mut out = Vec::with_capacity(lattice.cells() * 4);
    for i in 0..lattice.cells() {
        for (face, c) in scene.faces[i].iter().enumerate() {
            let w = match face {
                0 => f32::from(u8::from(scene.solid[i])),
                1 => scene.distance[i],
                _ => 0.0,
            };
            out.push([c[0], c[1], c[2], w]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::light2d::{Light2dSense, Light2dSpec, LightSample, distance_map};

    const GREY: [f32; 3] = [0.5, 0.5, 0.5];

    fn wall(x0: f32, y0: f32, x1: f32, y1: f32) -> Occluder {
        Occluder::Box {
            center: [(x0 + x1) * 0.5, (y0 + y1) * 0.5],
            half: [(x1 - x0) * 0.5, (y1 - y0) * 0.5],
            angle: 0.0,
        }
    }

    /// A magenta neon at `at`, shadowed by `walls`.
    fn neon(at: [f32; 2], walls: &[Occluder]) -> Light2dSense {
        let light = Light2dSpec {
            color: "#FF00FF".to_string(),
            intensity: 2.0,
            range: 400.0,
            shadows: true,
            softness: 2.0,
            ..Light2dSpec::default()
        }
        .sample(at, 0.0, 2.0, 0.0);
        let map = distance_map(at, light.range, walls);
        Light2dSense {
            enabled: true,
            ambient: [0.05; 3],
            lights: vec![light],
            maps: vec![Some(map)],
            ..Light2dSense::default()
        }
    }

    fn bounce(
        sense: &Light2dSense,
        walls: &[Occluder],
        center: [f32; 2],
        cell: f32,
    ) -> IndirectField {
        let surfaces: Vec<Surface> = walls
            .iter()
            .map(|o| Surface {
                occluder: *o,
                albedo: GREY,
            })
            .collect();
        let lattice = Lattice::around(center, [256.0, 256.0], cell);
        indirect(lattice, &surfaces, &|p| sense.direct_at(p), 1.0)
    }

    fn luma(c: [f32; 3]) -> f32 {
        0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    /// A wall at x 0-16 with a doorway at y 60-100 (or none), and a ceiling
    /// at y 100-116 running past it on both sides.
    fn corner(doorway: bool) -> Vec<Occluder> {
        let mut walls = vec![wall(-400.0, 100.0, 400.0, 116.0)];
        if doorway {
            walls.push(wall(0.0, -400.0, 16.0, 60.0));
        } else {
            walls.push(wall(0.0, -400.0, 16.0, 100.0));
        }
        walls
    }

    #[test]
    fn neon_bounces_around_a_corner_through_a_doorway() {
        let walls = corner(true);
        let sense = neon([-60.0, 0.0], &walls);
        let field = bounce(&sense, &walls, [0.0, 0.0], 8.0);
        let far = [80.0, -100.0];
        // No straight line from the neon reaches the far room...
        assert_eq!(sense.direct_at(far), [0.0; 3]);
        // ...but the ceiling it lights through the doorway does.
        let got = field.sample(far);
        assert!(got[0] > 0.005, "far room bounce {got:?}");
        // Magenta light off grey walls stays magenta.
        assert!(got[1] < got[0] * 0.05, "{got:?}");
        assert!((got[0] - got[2]).abs() < got[0] * 0.05, "{got:?}");

        let closed = corner(false);
        let dark = bounce(&neon([-60.0, 0.0], &closed), &closed, [0.0, 0.0], 8.0);
        let shut = dark.sample(far);
        assert!(
            shut[0] < got[0] * 0.05,
            "closing the door should end it: {shut:?} vs {got:?}"
        );
    }

    #[test]
    fn a_thin_wall_does_not_leak_bounce() {
        // A 4 px sprite wall, thinner than a cell, splits the world in two;
        // a back wall on the lit side gives the bounce something to come off.
        let walls = vec![
            wall(-2.0, -400.0, 2.0, 400.0),
            wall(-200.0, -400.0, -184.0, 400.0),
        ];
        let sense = neon([-60.0, 0.0], &walls);
        for cell in [8.0, 16.0] {
            let field = bounce(&sense, &walls, [0.0, 0.0], cell);
            let mean = |x0: f32, x1: f32| {
                let mut sum = 0.0;
                let mut n = 0.0;
                for i in 0..20 {
                    for j in 0..20 {
                        let p = [
                            x0 + (x1 - x0) * i as f32 / 19.0,
                            -150.0 + 300.0 * j as f32 / 19.0,
                        ];
                        sum += luma(field.sample(p));
                        n += 1.0;
                    }
                }
                sum / n
            };
            let lit = mean(-170.0, -30.0);
            let dark = mean(30.0, 170.0);
            assert!(lit > 0.0, "cell {cell}: no bounce on the lit side");
            assert!(
                dark <= lit * 0.02,
                "cell {cell}: leak {:.3}%",
                dark / lit * 100.0
            );
        }
    }

    #[test]
    fn bounce_follows_a_moving_neon_without_popping() {
        let walls = corner(true);
        let points: Vec<[f32; 2]> = (0..8)
            .flat_map(|i| (0..4).map(move |j| [40.0 + i as f32 * 16.0, -40.0 - j as f32 * 30.0]))
            .collect();
        // Exact visibility, so the shadow map's 256 directions don't step
        // the light the walls receive: this measures the cascades alone.
        let mut runs: Vec<Vec<f32>> = Vec::new();
        for step in 0..64 {
            let at = [-60.0 + step as f32 * 0.25, -20.0];
            let light = neon(at, &walls).lights.remove(0);
            let lit = |p: [f32; 2]| {
                let (dx, dy) = (p[0] - at[0], p[1] - at[1]);
                let d = (dx * dx + dy * dy).sqrt();
                let dir = [dx / d, dy / d];
                if walls.iter().any(|w| w.hit(at, dir).is_some_and(|t| t < d)) {
                    [0.0; 3]
                } else {
                    light.at(None, p)
                }
            };
            let surfaces: Vec<Surface> = walls
                .iter()
                .map(|o| Surface {
                    occluder: *o,
                    albedo: GREY,
                })
                .collect();
            let lattice = Lattice::around([0.0, 0.0], [256.0, 256.0], 8.0);
            let field = indirect(lattice, &surfaces, &lit, 1.0);
            runs.push(points.iter().map(|p| luma(field.sample(*p))).collect());
        }
        // Each point's jumps against its own mean over the run; points the
        // bounce barely reaches are left out.
        let overall = runs.iter().flatten().sum::<f32>() / (runs.len() * points.len()) as f32;
        let mut jumps = Vec::new();
        for j in 0..points.len() {
            let mean = runs.iter().map(|r| r[j]).sum::<f32>() / runs.len() as f32;
            if mean < overall * 0.05 {
                continue;
            }
            for w in runs.windows(2) {
                jumps.push((w[1][j] - w[0][j]).abs() / mean);
            }
        }
        assert!(jumps.len() > 100, "too few lit points");
        jumps.sort_by(f32::total_cmp);
        let p99 = jumps[jumps.len() * 99 / 100];
        assert!(
            p99 < 0.05,
            "99th percentile jump {:.2}% of the local mean",
            p99 * 100.0
        );
        let (first, last) = (runs[0].iter().sum::<f32>(), runs[63].iter().sum::<f32>());
        assert!(
            first > 0.0 && (last - first).abs() > 1e-6,
            "it should change as the neon moves"
        );
    }

    /// Direct light with exact visibility against `walls`.
    fn exact(light: &LightSample, walls: &[Occluder], p: [f32; 2]) -> [f32; 3] {
        let at = light.position;
        let (dx, dy) = (p[0] - at[0], p[1] - at[1]);
        let d = (dx * dx + dy * dy).sqrt();
        if d < 1e-4 {
            return light.at(None, p);
        }
        let dir = [dx / d, dy / d];
        if walls.iter().any(|w| w.hit(at, dir).is_some_and(|t| t < d)) {
            [0.0; 3]
        } else {
            light.at(None, p)
        }
    }

    #[test]
    fn bounce_matches_a_traced_reference() {
        // Reference: from each point, 4096 rays to the first wall, which
        // gives back the direct light just in front of where they land.
        let walls = corner(true);
        let light = neon([-60.0, 0.0], &walls).lights.remove(0);
        let surfaces: Vec<Surface> = walls
            .iter()
            .map(|o| Surface {
                occluder: *o,
                albedo: GREY,
            })
            .collect();
        let lattice = Lattice::around([0.0, 0.0], [256.0, 256.0], 8.0);
        let field = indirect(lattice, &surfaces, &|p| exact(&light, &walls, p), 1.0);
        let reference = |p: [f32; 2]| {
            let n = 4096;
            let mut sum = 0.0;
            for i in 0..n {
                let angle = (i as f32 + 0.5) / n as f32 * TAU;
                let dir = [angle.cos(), angle.sin()];
                let Some(t) = walls.iter().filter_map(|w| w.hit(p, dir)).reduce(f32::min) else {
                    continue;
                };
                let front = [p[0] + dir[0] * (t - 1.0), p[1] + dir[1] * (t - 1.0)];
                sum += luma(exact(&light, &walls, front)) * GREY[1];
            }
            sum / n as f32
        };
        let mut err = 0.0;
        let mut total = 0.0;
        let (mut sum_got, mut sum_want) = (0.0, 0.0);
        for i in 0..6 {
            for j in 0..6 {
                let p = [40.0 + i as f32 * 24.0, -20.0 - j as f32 * 30.0];
                let (got, want) = (luma(field.sample(p)), reference(p));
                err += (got - want).powi(2);
                total += want * want;
                (sum_got, sum_want) = (sum_got + got, sum_want + want);
            }
        }
        let relative = (err / total).sqrt();
        // The doorway's edges sit on cell centres here, the worst case for
        // an 8 unit cell; at 4 units this is about 2%.
        assert!(
            relative < 0.15,
            "relative RMS error {:.1}%",
            relative * 100.0
        );
        assert!(
            sum_got > sum_want * 0.85,
            "the bounce reads {:.0}% of the reference",
            sum_got / sum_want * 100.0
        );
    }

    #[test]
    fn panning_the_camera_moves_no_probe() {
        // A closed room that both views hold whole.
        let walls = vec![
            wall(-120.0, 100.0, 120.0, 116.0),
            wall(-120.0, -116.0, 120.0, -100.0),
            wall(0.0, -100.0, 16.0, 60.0),
        ];
        let sense = neon([-60.0, 0.0], &walls);
        let a = bounce(&sense, &walls, [0.0, 0.0], 8.0);
        let lattice = Lattice::around([0.0; 2], [256.0; 2], 8.0);
        let snap = lattice.cell * (1usize << (lattice.levels - 1)) as f32;
        let b = bounce(&sense, &walls, [snap, 0.0], 8.0);
        let c = bounce(&sense, &walls, [3.0, -5.0], 8.0);
        for field in [&b, &c] {
            for k in 0..2 {
                let shift = (field.origin[k] - a.origin[k]) / snap;
                assert_eq!(shift, shift.round(), "{:?} vs {:?}", field.origin, a.origin);
            }
        }
        // Away from the views' edges, where both read the same probes.
        for p in [[80.0, -60.0], [-40.0, 40.0], [30.0, 80.0]] {
            let x = a.sample(p);
            assert!(x[0] > 0.0, "{p:?} should see bounce");
            for y in [b.sample(p), c.sample(p)] {
                for k in 0..3 {
                    assert!((x[k] - y[k]).abs() <= x[k] * 1e-3, "{p:?}: {x:?} vs {y:?}");
                }
            }
        }
    }

    #[test]
    fn no_walls_no_bounce() {
        let sense = neon([0.0, 0.0], &[]);
        let field = bounce(&sense, &[], [0.0, 0.0], 8.0);
        assert!(field.data.iter().all(|c| *c == [0.0; 3]));
    }

    #[test]
    fn packed_cells_mark_walls_and_how_far_they_are() {
        let walls = [wall(-8.0, -200.0, 8.0, 200.0)];
        let surfaces = [Surface {
            occluder: walls[0],
            albedo: GREY,
        }];
        let sense = neon([-100.0, 0.0], &walls);
        let lattice = Lattice::around([0.0, 0.0], [256.0, 256.0], 8.0);
        let direct = |p: [f32; 2]| sense.direct_at(p);
        let cells = pack(lattice, &surfaces, &direct);
        assert_eq!(cells.len(), lattice.width * lattice.height * 4);
        let row = lattice.height / 2 * lattice.width;
        // The wall's west cell, facing the neon.
        let x = ((-4.0 - lattice.origin[0]) / lattice.cell) as usize;
        let wall = &cells[(row + x) * 4..][..4];
        assert_eq!(wall[0][3], 1.0);
        assert_eq!(wall[1][3], 0.0);
        // The face toward the neon glows; the one against the wall's other
        // cell doesn't.
        assert!(wall[0][0] > 0.0 && wall[1][0] == 0.0, "{wall:?}");
        let open = &cells[(row + x - 3) * 4..][..4];
        assert_eq!(open[0][3], 0.0);
        assert_eq!(open[1][3], 3.0, "{open:?}");
    }

    #[test]
    fn the_lattice_fits_the_view_and_snaps() {
        let l = Lattice::around([10.0, 10.0], [400.0, 300.0], 8.0);
        assert!(l.width <= MAX_CELLS && l.height <= MAX_CELLS, "{l:?}");
        assert!(l.origin[0] <= 10.0 - 400.0 && l.origin[1] <= 10.0 - 300.0);
        assert!(l.origin[0] + l.width as f32 * l.cell >= 410.0);
        let steps = 1usize << (l.levels - 1);
        assert_eq!(l.width % steps, 0);
        assert_eq!(l.height % steps, 0);
        // Far reach: the last level's rays cover the view's diagonal.
        let diag = (l.width.pow(2) + l.height.pow(2)) as f32;
        assert!(interval_start(l.levels) >= diag.sqrt() * 0.5);
        // A huge view takes bigger cells, not more of them.
        let wide = Lattice::around([0.0; 2], [5000.0, 5000.0], 8.0);
        assert!(wide.width <= MAX_CELLS && wide.cell > 8.0);
        // Room for more cells keeps them finer over the same view.
        let roomy = Lattice::around_within([0.0; 2], [664.0, 514.0], 8.0, 256);
        let tight = Lattice::around([0.0; 2], [664.0, 514.0], 8.0);
        assert!(
            roomy.width <= 256 && roomy.cell < tight.cell,
            "{roomy:?} {tight:?}"
        );
    }

    #[test]
    fn distance_field_is_euclidean() {
        let (w, h) = (9, 7);
        let mut solid = vec![false; w * h];
        solid[3 * w + 4] = true;
        let d = distance_field(&solid, w, h);
        assert_eq!(d[3 * w + 4], 0.0);
        assert!((d[3 * w + 7] - 3.0).abs() < 1e-5);
        assert!((d[6 * w + 8] - 5.0).abs() < 1e-5);
        let empty = distance_field(&vec![false; w * h], w, h);
        assert!(empty.iter().all(|d| *d > 1e5));
    }

    #[test]
    fn a_thin_wall_still_fills_a_cell() {
        let lattice = Lattice::around([0.0, 0.0], [64.0, 64.0], 8.0);
        let mut hits = Vec::new();
        rasterize(&lattice, &wall(1.0, -20.0, 3.0, 20.0), |i| hits.push(i));
        assert!(!hits.is_empty());
        // A tile edge on a cell edge does not spill into the next cell.
        let mut edge = Vec::new();
        rasterize(&lattice, &wall(0.0, 0.0, 16.0, 16.0), |i| edge.push(i));
        assert_eq!(edge.len(), 4);
        // A wall ends where it ends: 60 units of wall is 7 rows and a half
        // row left open, not 8.
        let mut tall = Vec::new();
        rasterize(&lattice, &wall(0.0, 0.0, 16.0, 60.0), |i| tall.push(i));
        assert_eq!(tall.len(), 14);
    }

    #[test]
    fn a_thin_slanted_wall_has_no_gaps() {
        // Rays step cell to cell through faces, so the wall's cells must
        // join by faces, not only at corners.
        let lattice = Lattice::around([0.0, 0.0], [64.0, 64.0], 8.0);
        let (w, h) = (lattice.width, lattice.height);
        for angle in [0.3f32, 0.785, 1.1] {
            let mut solid = vec![false; w * h];
            let slant = Occluder::Box {
                center: [0.0, 0.0],
                half: [200.0, 1.0],
                angle,
            };
            rasterize(&lattice, &slant, |i| solid[i] = true);
            // Flood the open cells from the corner below the wall; the corner
            // above it stays dry.
            let mut seen = vec![false; w * h];
            let mut todo = vec![w - 1];
            seen[w - 1] = true;
            while let Some(i) = todo.pop() {
                let (x, y) = (i % w, i / w);
                let mut visit = |nx: usize, ny: usize| {
                    let j = ny * w + nx;
                    if !solid[j] && !seen[j] {
                        seen[j] = true;
                        todo.push(j);
                    }
                };
                if x > 0 {
                    visit(x - 1, y);
                }
                if x + 1 < w {
                    visit(x + 1, y);
                }
                if y > 0 {
                    visit(x, y - 1);
                }
                if y + 1 < h {
                    visit(x, y + 1);
                }
            }
            assert!(!seen[w * h - w], "light leaks through at angle {angle}");
        }
    }

    #[test]
    fn the_shader_and_the_cpu_sample_the_same_way() {
        let field = IndirectField {
            origin: [0.0, 0.0],
            cell: 10.0,
            width: 2,
            height: 1,
            data: vec![[0.0; 3], [1.0; 3]],
        };
        // Cell centres hold their value; between them it blends; past the
        // last centre it holds; outside it is dark.
        assert_eq!(field.sample([5.0, 5.0])[0], 0.0);
        assert!((field.sample([10.0, 5.0])[0] - 0.5).abs() < 1e-6);
        assert_eq!(field.sample([18.0, 5.0])[0], 1.0);
        assert_eq!(field.sample([25.0, 5.0])[0], 0.0);
        assert_eq!(field.rgba16().len(), 2 * 8);
    }
}
