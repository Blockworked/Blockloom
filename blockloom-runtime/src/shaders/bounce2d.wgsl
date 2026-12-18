// 2D bounce by radiance cascades on the graphics card: the same passes as
// `blockloom_core::radiance2d::indirect`, one dispatch a level from the top
// down, then one that averages level 0 into the field. Change the two
// together.

const SQRT_2: f32 = 1.41421356237;
const FAR: f32 = 1.0e30;
// How close two crossings are, per cell travelled, to count as one corner.
const TIE: f32 = 1.0e-5;
// Enough steps to cross the largest lattice corner to corner, cell by cell.
const MAX_STEPS: u32 = 1024u;

struct Params {
    // The lattice, in cells.
    size: vec2<u32>,
    // This level's probes, and the level above's.
    probes: vec2<u32>,
    upper_probes: vec2<u32>,
    spacing: u32,
    upper_spacing: u32,
    dirs: u32,
    upper_dirs: u32,
    level: u32,
    // 1 on the top level, which has nothing above to merge.
    top: u32,
    // The interval this level traces, in cells.
    t0: f32,
    t1: f32,
    strength: f32,
    pad: f32,
}

@group(0) @binding(0) var<uniform> params: Params;
// Four per cell: the light leaving its west, east, south and north faces.
// The first face's alpha is 1 for a wall, the second's the distance in cells
// to the nearest wall.
@group(0) @binding(1) var<storage, read> cells: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> upper: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> rays: array<vec4<f32>>;
// Every level's directions, level 0's first, worked out by the processor:
// a ray from a cell centre at 45 degrees runs through cell corners, where the
// last bit of a cosine decides which cell it enters.
@group(0) @binding(4) var<storage, read> directions: array<vec2<f32>>;

fn cell_at(x: i32, y: i32) -> u32 {
    return (u32(y) * params.size.x + u32(x)) * 4u;
}

fn is_solid(x: i32, y: i32) -> bool {
    return cells[cell_at(x, y)].w > 0.5;
}

fn inside(x: i32, y: i32) -> bool {
    return x >= 0 && y >= 0 && x < i32(params.size.x) && y < i32(params.size.y);
}

fn cell_of(p: vec2<f32>) -> vec2<i32> {
    let top = vec2<i32>(params.size) - vec2<i32>(1);
    return clamp(vec2<i32>(floor(p)), vec2<i32>(0), top);
}

// Direction `a` of this level: the levels below hold 4, 16, 64, ... each.
fn direction(a: u32) -> vec2<f32> {
    return directions[(params.dirs - 4u) / 3u + a];
}

// Light and transmittance along `dir` from `t0` to `t1` cells past `origin`.
fn trace(origin: vec2<f32>, dir: vec2<f32>, t0: f32, t1: f32, leave_start: bool) -> vec4<f32> {
    let clear = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    let size = vec2<f32>(params.size);
    var lo = t0;
    var hi = t1;
    for (var axis = 0; axis < 2; axis++) {
        if (abs(dir[axis]) < 1.0e-9) {
            if (origin[axis] < 0.0 || origin[axis] >= size[axis]) {
                return clear;
            }
            continue;
        }
        let a = (0.0 - origin[axis]) / dir[axis];
        let b = (size[axis] - origin[axis]) / dir[axis];
        lo = max(lo, min(a, b));
        hi = min(hi, max(a, b));
    }
    if (lo >= hi) {
        return clear;
    }
    let start_inside = lo <= t0;
    var t = lo;
    var c = cell_of(origin + dir * (t + 1.0e-4));
    if (is_solid(c.x, c.y) && !(leave_start && start_inside)) {
        return vec4<f32>(0.0);
    }
    var skipping_start = is_solid(c.x, c.y);
    let stride = select(vec2<i32>(-1), vec2<i32>(1), dir >= vec2<f32>(0.0));
    for (var n = 0u; n < MAX_STEPS; n++) {
        if (!skipping_start) {
            let jump = cells[cell_at(c.x, c.y) + 1u].w - SQRT_2;
            if (jump > 1.0) {
                t += jump;
                if (t >= hi) {
                    return clear;
                }
                c = cell_of(origin + dir * t);
                continue;
            }
        }
        let p = origin + dir * t;
        let edge = vec2<f32>(c + max(stride, vec2<i32>(0)));
        var nx = FAR;
        var ny = FAR;
        if (dir.x != 0.0) {
            nx = t + max((edge.x - p.x) / dir.x, 0.0);
        }
        if (dir.y != 0.0) {
            ny = t + max((edge.y - p.y) / dir.y, 0.0);
        }
        // Through a corner, within rounding: hit a wall on either side
        // rather than slip between them, as the processor does.
        var take_x = nx <= ny;
        if (abs(nx - ny) <= TIE * max(t, 1.0)) {
            let xc = c + vec2<i32>(stride.x, 0);
            let yc = c + vec2<i32>(0, stride.y);
            let x_solid = inside(xc.x, xc.y) && is_solid(xc.x, xc.y);
            let y_solid = inside(yc.x, yc.y) && is_solid(yc.x, yc.y);
            take_x = x_solid || !y_solid;
        }
        var face = 0u;
        if (take_x) {
            t = nx;
            c.x += stride.x;
            face = select(1u, 0u, stride.x > 0);
        } else {
            t = ny;
            c.y += stride.y;
            face = select(3u, 2u, stride.y > 0);
        }
        if (t >= hi || !inside(c.x, c.y)) {
            return clear;
        }
        skipping_start = false;
        if (is_solid(c.x, c.y)) {
            return vec4<f32>(cells[cell_at(c.x, c.y) + face].rgb, 0.0);
        }
    }
    return clear;
}

@compute @workgroup_size(64)
fn cascade(@builtin(global_invocation_id) id: vec3<u32>) {
    let index = id.x;
    if (index >= params.probes.x * params.probes.y * params.dirs) {
        return;
    }
    let a = index % params.dirs;
    let probe = index / params.dirs;
    let at = vec2<u32>(probe % params.probes.x, probe / params.probes.x);
    let pos = (vec2<f32>(at) + 0.5) * f32(params.spacing);
    let dir = direction(a);
    let first = params.level == 0u;
    if (params.top == 1u) {
        rays[index] = trace(pos, dir, params.t0, params.t1, first);
        return;
    }
    // The bilinear fix: one interval to each of the four nearest probes
    // above, carried on with that probe's light over the four directions
    // that split this one.
    let u = pos / f32(params.upper_spacing) - 0.5;
    let base = floor(u);
    let f = u - base;
    let start = pos + dir * params.t0;
    var merged = vec4<f32>(0.0);
    for (var k = 0u; k < 4u; k++) {
        let corner = vec2<f32>(f32(k & 1u), f32(k >> 1u));
        let w = mix(1.0 - f.x, f.x, corner.x) * mix(1.0 - f.y, f.y, corner.y);
        if (w <= 0.0) {
            continue;
        }
        let top = vec2<i32>(params.upper_probes) - vec2<i32>(1);
        let q = clamp(vec2<i32>(base + corner), vec2<i32>(0), top);
        let q_pos = (vec2<f32>(q) + 0.5) * f32(params.upper_spacing);
        let end = q_pos + dir * params.t1;
        let span = end - start;
        let reach = length(span);
        var ray = vec4<f32>(0.0, 0.0, 0.0, 1.0);
        if (reach > 1.0e-6) {
            ray = trace(start, span / reach, 0.0, reach, first);
        }
        let child = (u32(q.y) * params.upper_probes.x + u32(q.x)) * params.upper_dirs + a * 4u;
        let far = (upper[child] + upper[child + 1u] + upper[child + 2u] + upper[child + 3u]) * 0.25;
        merged += w * vec4<f32>(ray.rgb + ray.a * far.rgb, ray.a * far.a);
    }
    rays[index] = merged;
}

// Level 0's four directions averaged, one value a cell, row by row from the
// bottom. Level 0's rays are bound as `upper` here and the field as `rays`.
@compute @workgroup_size(8, 8)
fn resolve(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= params.size.x || id.y >= params.size.y) {
        return;
    }
    let base = (id.y * params.size.x + id.x) * 4u;
    let sum = upper[base] + upper[base + 1u] + upper[base + 2u] + upper[base + 3u];
    rays[id.y * params.size.x + id.x] = vec4<f32>(sum.rgb * (params.strength * 0.25), 1.0);
}
