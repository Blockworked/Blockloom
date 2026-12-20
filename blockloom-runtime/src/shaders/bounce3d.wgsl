// One workgroup per brick. The six faces share the same traced rays.
struct Params {
    origin: vec3f, cell: f32,
    dims: vec3u, light_count: u32,
    center: vec3f, ray_count: u32,
    extent: vec3f, far: f32,
    inverse_rotation: vec4f,
    bricks: vec3u, offset: f32,
}

struct Surface {
    albedo: vec4f,
    emission: vec4f,
}

struct Light {
    position: vec3f, inverse_range_squared: f32,
    direction: vec3f, cone_scale: f32,
    intensity: vec3f, cone_offset: f32,
}

struct Ray {
    direction: vec4f,
    sky: vec4f,
}

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> cells: array<u32>;
@group(0) @binding(2) var<storage, read> surfaces: array<Surface>;
@group(0) @binding(3) var<storage, read> lights: array<Light>;
@group(0) @binding(4) var<storage, read> previous: array<vec4f>;
@group(0) @binding(5) var<storage, read> origins: array<vec4f>;
@group(0) @binding(6) var<storage, read> rays: array<Ray>;
@group(0) @binding(7) var<storage, read_write> result: array<vec4f>;

struct Hit {
    normal: vec3f,
    id: u32,
    point: vec3f,
}

// Amanatides and Woo, with the same edge tie order as VoxelScene::trace.
fn trace(start: vec3f, direction: vec3f, limit: f32) -> Hit {
    let dir = normalize(direction);
    let parallel = dir == vec3f(0.0);
    let hi = p.origin + vec3f(p.dims) * p.cell;
    if any(parallel & ((start < p.origin) | (start > hi))) {
        return Hit();
    }
    let safe = select(dir, vec3f(1.0), parallel);
    let a = (p.origin - start) / safe;
    let b = (hi - start) / safe;
    let near = select(min(a, b), vec3f(-1e30), parallel);
    let far = select(max(a, b), vec3f(1e30), parallel);
    var t = max(0.0, max(near.x, max(near.y, near.z)));
    let end = min(limit, min(far.x, min(far.y, far.z)));
    if t > end {
        return Hit();
    }
    let at = (start + dir * t - p.origin) / p.cell;
    var cell = clamp(vec3i(floor(at)), vec3i(0), vec3i(p.dims) - 1);
    let positive = dir > vec3f(0.0);
    let step = select(vec3i(-1), vec3i(1), positive);
    let boundary = p.origin + vec3f(cell + select(vec3i(0), vec3i(1), positive)) * p.cell;
    var next = select((boundary - start) / safe, vec3f(1e30), parallel);
    let delta = p.cell / abs(safe);
    var axis = 3u;
    if t > 0.0 {
        axis = select(select(2u, 1u, near.y >= near.z), 0u, near.x >= max(near.y, near.z));
    }
    while all(vec3u(cell) < p.dims) && t <= end {
        let c = vec3u(cell);
        let i = c.x + p.dims.x * (c.y + p.dims.y * c.z);
        let id = (cells[i / 4u] >> ((i % 4u) * 8u)) & 255u;
        if id != 0u {
            var normal = vec3f(0.0);
            if axis < 3u {
                normal[axis] = -f32(step[axis]);
            }
            return Hit(normal, id, start + dir * t);
        }
        axis = select(select(2u, 1u, next.y < next.z), 0u, next.x < min(next.y, next.z));
        t = next[axis];
        cell[axis] += step[axis];
        next[axis] += delta[axis];
    }
    return Hit();
}

fn direct(point: vec3f, normal: vec3f) -> vec3f {
    var sum = vec3f(0.0);
    for (var i = 0u; i < p.light_count; i++) {
        let light = lights[i];
        var toward = -light.direction;
        var distance = p.far;
        var scale = light.intensity;
        if light.inverse_range_squared >= 0.0 {
            let span = light.position - point;
            let d2 = dot(span, span);
            if d2 == 0.0 {
                continue;
            }
            distance = sqrt(d2);
            toward = span / distance;
            let factor = d2 * light.inverse_range_squared;
            let fade = saturate(1.0 - factor * factor);
            let cone = saturate(dot(-toward, light.direction) * light.cone_scale + light.cone_offset);
            scale *= (fade * fade / max(d2, 1e-4)) * (cone * cone);
        }
        let cosine = dot(normal, toward);
        if cosine <= 0.0 || all(scale <= vec3f(0.0)) {
            continue;
        }
        if trace(point, toward, distance).id == 0u {
            sum += scale * cosine;
        }
    }
    return sum;
}

fn local(v: vec3f) -> vec3f {
    let q = p.inverse_rotation;
    return v + 2.0 * cross(q.xyz, cross(q.xyz, v) + q.w * v);
}

// Trilinear interpolation of ambient cubes in the previous pass.
fn feedback(point: vec3f, normal: vec3f) -> vec3f {
    let pos = local(point - p.center) / p.extent;
    if any(abs(pos) > vec3f(0.5001)) {
        return vec3f(0.0);
    }
    let n = local(normal);
    let face = select(vec3u(1, 3, 5), vec3u(0, 2, 4), n >= vec3f(0.0));
    let size = vec3f(p.bricks);
    let at = clamp((pos + 0.5) * size - 0.5, vec3f(0.0), size - 1.0);
    let f = fract(at);
    var sum = vec3f(0.0);
    for (var i = 0u; i < 8u; i++) {
        let high = vec3u(i, i >> 1u, i >> 2u) & vec3u(1u);
        let w = select(1.0 - f, f, high != vec3u(0u));
        let weight = w.x * w.y * w.z;
        if weight == 0.0 {
            continue;
        }
        let c = vec3u(at) + high;
        let base = 6u * (c.x + p.bricks.x * (c.y + p.bricks.y * c.z));
        let rgb = n.x * n.x * previous[base + face.x].xyz
                + n.y * n.y * previous[base + face.y].xyz
                + n.z * n.z * previous[base + face.z].xyz;
        sum += rgb * weight;
    }
    return sum;
}

fn radiance(origin: vec3f, ray: Ray) -> vec3f {
    let hit = trace(origin, ray.direction.xyz, p.far);
    if hit.id == 0u {
        return ray.sky.xyz;
    }
    if all(hit.normal == vec3f(0.0)) {
        return vec3f(0.0);
    }
    let point = hit.point + hit.normal * p.offset;
    let surface = surfaces[hit.id - 1u];
    let pi = 3.14159265;
    return surface.emission.xyz + surface.albedo.xyz / pi *
        (direct(point, hit.normal) + feedback(point, hit.normal) * pi);
}

var<workgroup> samples: array<vec3f, 256>;

@compute @workgroup_size(64)
fn bounce(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_index) lane: u32) {
    let origin = origins[group.x];
    for (var i = lane; i < p.ray_count; i += 64u) {
        if origin.w != 0.0 {
            samples[i] = radiance(origin.xyz, rays[i]);
        }
    }
    workgroupBarrier();
    if lane < 6u {
        let sign = select(1.0, -1.0, lane % 2u == 1u);
        var sum = vec3f(0.0);
        var weight = 0.0;
        for (var i = 0u; i < p.ray_count; i++) {
            let cosine = max(0.0, rays[i].direction[lane / 2u] * sign);
            sum += samples[i] * cosine;
            weight += cosine;
        }
        result[group.x * 6u + lane] = vec4f(sum / max(weight, 1e-6), origin.w);
    }
}
