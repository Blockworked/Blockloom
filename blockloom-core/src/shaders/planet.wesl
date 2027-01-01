// A planet as light sees it: its air, its clouds and where the sun stands
// over each place on it. The ground, the sea and the air over both read one
// record and the same two tables, so what one shows never disagrees with
// another, from the ground or from space. `blockloom_planet::air` does the
// same sums on the CPU, and its tests are about those.

const PI: f32 = 3.14159265358979;
// Texels of the tables: sun angles across; heights down, then the sky.
const COLUMNS: f32 = 64.0;
const ROWS: f32 = 32.0;
// Lattice cells along a side of the noise before it repeats.
const CELLS: f32 = 8.0;

// `draw::BodyData`, field for field.
struct PlanetBody {
    // Its middle in the world, and metres from there to height 0.
    middle: vec4<f32>,
    // From the world's axes to its own, and what clouds turned on from there.
    turn: vec4<f32>,
    cloud_turn: vec4<f32>,
    // Towards the sun, and the sine of half the sun's width.
    sun: vec4<f32>,
    // Sunlight over the air, lux, and the share of it a night still has.
    light: vec4<f32>,
    // Scattered a metre at height 0, and metres over which the air thins.
    scatter: vec4<f32>,
    // The same for haze, then how far forward it scatters, and the share of
    // light that bounced more than once.
    haze: vec4<f32>,
    // Metres from the middle to where the air ends, its tables' layer, 1
    // with air, seconds.
    air: vec4<f32>,
    // Metres from the middle to the clouds' floor and top, cover, size.
    clouds: vec4<f32>,
    // Their color and density. No density is no clouds.
    cloud_color: vec4<f32>,
    // Metres from the middle to the sea, how clear, wave height, wave size.
    // No metres is no sea.
    sea: vec4<f32>,
    shallow: vec4<f32>,
    // And the foam.
    deep: vec4<f32>,
    // In a star system: metres to the star, its radius, and how many bodies
    // may stand before it. No metres for a sun too far off to have a place.
    star: vec4<f32>,
    // Those bodies, from this one's middle, and their radius.
    before: array<vec4<f32>, 3>,
}

// Light from a stretch of a ray, and what it leaves of what lies behind.
struct Stretch {
    light: vec3<f32>,
    through: vec3<f32>,
}

fn then(front: Stretch, behind: Stretch) -> Stretch {
    return Stretch(front.light + front.through * behind.light, front.through * behind.through);
}

fn turned(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

// Where a ray's line is inside a ball round the origin, behind the eye too.
// The second is under the first when it misses. Worked out from where it
// passes closest, which keeps its digits from far away.
fn in_ball(eye: vec3<f32>, way: vec3<f32>, radius: f32) -> vec2<f32> {
    let close = -dot(eye, way);
    let off = length(eye + way * close);
    let half = (radius - off) * (radius + off);
    if half <= 0.0 {
        return vec2<f32>(1.0, -1.0);
    }
    return vec2<f32>(close - sqrt(half), close + sqrt(half));
}

// Towards the sun from a place, which is from the body's middle.
fn to_star(body: PlanetBody, at: vec3<f32>) -> vec3<f32> {
    if body.star.x <= 0.0 {
        return body.sun.xyz;
    }
    return normalize(body.sun.xyz * body.star.x - at);
}

// The share of a disk of radius `wide` that one of radius `other` hides, with
// their middles `off` apart.
fn covered(wide: f32, other: f32, off: f32) -> f32 {
    if off >= wide + other {
        return 0.0;
    }
    if off <= abs(wide - other) {
        return min(1.0, other * other / (wide * wide));
    }
    let x = (off * off + wide * wide - other * other) / (2.0 * off);
    let a = acos(clamp(x / wide, -1.0, 1.0));
    let b = acos(clamp((off - x) / other, -1.0, 1.0));
    let both = wide * wide * (a - 0.5 * sin(2.0 * a)) + other * other * (b - 0.5 * sin(2.0 * b));
    return saturate(both / (PI * wide * wide));
}

// How much of the star something of radius `block.w` hides from a place, all
// counted from one point.
fn hides(star: vec4<f32>, block: vec4<f32>, at: vec3<f32>) -> f32 {
    let way = star.xyz - at;
    let far = length(way);
    let there = block.xyz - at;
    let along = dot(there, way) / far;
    if along <= 0.0 || along >= far {
        return 0.0;
    }
    let off = length(there - way * (along / far)) / along;
    return covered(star.w / far, block.w / along, off);
}

// The share of the star that other bodies leave to a place.
fn lit_share(body: PlanetBody, at: vec3<f32>) -> f32 {
    var share = 1.0;
    let star = vec4<f32>(body.sun.xyz * body.star.x, body.star.y);
    for (var k = 0; k < i32(body.star.z); k++) {
        share -= hides(star, body.before[k], at);
    }
    return max(share, 0.0);
}

// How thick the air and the haze are at a height, against height 0.
fn density(body: PlanetBody, height: f32) -> vec2<f32> {
    let deep = body.air.x - body.middle.w;
    let end = smoothstep(0.0, 1.0, (deep - height) / (deep * 0.25));
    let h = max(height, 0.0);
    return exp(-h / vec2<f32>(body.scatter.w, body.haze.y)) * end;
}

// The share of sunlight that reaches a height where the sun stands at `up`,
// the cosine from straight up.
fn sun_at(body: PlanetBody, tables: texture_2d_array<f32>, even: sampler, height: f32, up: f32) -> vec3<f32> {
    let h = max(height, 0.0);
    let deep = body.air.x - body.middle.w;
    let share = body.middle.w / (body.middle.w + h);
    let horizon = -sqrt(max((1.0 - share) * (1.0 + share), 0.0));
    let off = clamp(up, -1.0, 1.0) - horizon;
    let t = select(sqrt(off / (1.0 - horizon)), -sqrt(-off / (horizon + 1.0)), off < 0.0);
    let u = ((t + 1.0) * 0.5 * (COLUMNS - 1.0) + 0.5) / COLUMNS;
    let v = (sqrt(saturate(h / deep)) * (ROWS - 1.0) + 0.5) / (ROWS + 1.0);
    return textureSampleLevel(tables, even, vec2<f32>(u, v), i32(body.air.y), 0.0).rgb;
}

// The whole sky's light on level ground, as a share of sunlight.
fn sky_at(body: PlanetBody, tables: texture_2d_array<f32>, even: sampler, up: f32) -> vec3<f32> {
    let t = sign(up) * sqrt(min(abs(up), 1.0));
    let u = ((t + 1.0) * 0.5 * (COLUMNS - 1.0) + 0.5) / COLUMNS;
    return textureSampleLevel(tables, even, vec2<f32>(u, (ROWS + 0.5) / (ROWS + 1.0)), i32(body.air.y), 0.0).rgb;
}

// How much air and haze scatter towards an eye looking `along` the sun's
// light by so much.
fn phases(body: PlanetBody, along: f32) -> vec2<f32> {
    let g = body.haze.z;
    let air = 0.75 * (1.0 + along * along) / (4.0 * PI);
    let haze = (1.0 - g * g) / (4.0 * PI * pow(1.0 + g * g - 2.0 * g * along, 1.5));
    return vec2<f32>(air, haze);
}

// Clear air between two distances along a ray, for a sun of strength one.
// `eye` is from the planet's middle; `jitter` moves the steps, 0 to 1.
fn clear_air(
    body: PlanetBody, tables: texture_2d_array<f32>, even: sampler,
    eye: vec3<f32>, way: vec3<f32>, from_: f32, to: f32, steps: i32, jitter: f32,
) -> Stretch {
    var all = Stretch(vec3<f32>(0.0), vec3<f32>(1.0));
    if to <= from_ || body.air.z < 0.5 {
        return all;
    }
    let level = body.haze.w / (4.0 * PI);
    // Air is thickest where the ray is lowest, so the steps are short there:
    // they are even in the angle that the lowest point sees them at.
    let low = clamp(-dot(eye, way), from_, to);
    let sun = to_star(body, eye + way * low);
    let phase = phases(body, dot(way, sun));
    let deep = max(length(eye + way * low) * 0.12, 1.0);
    let first = atan((from_ - low) / deep);
    let turn = (atan((to - low) / deep) - first) / f32(steps);
    var start = from_;
    for (var k = 0; k < steps; k++) {
        let end = low + deep * tan(first + turn * f32(k + 1));
        let long = end - start;
        let at = eye + way * (start + jitter * long);
        start = end;
        let r = length(at);
        let thick = density(body, r - body.middle.w);
        let up = dot(at, sun) / r;
        let share = lit_share(body, at);
        let lit = sun_at(body, tables, even, r - body.middle.w, up) * share;
        let sky = sky_at(body, tables, even, up) * share;
        let s = body.scatter.rgb * thick.x;
        let h = vec3<f32>(body.haze.x * thick.y);
        let light = lit * (s * phase.x + h * phase.y) + sky * (s + h) * level;
        let lost = s + h * 1.1;
        let keep = exp(-lost * long);
        let gives = select(light * long, light * (1.0 - keep) / max(lost, vec3<f32>(1e-12)), lost * long > vec3<f32>(1e-5));
        all = then(all, Stretch(gives, keep));
    }
    return all;
}

// How thick the clouds are at a place, from the planet's middle in the
// world's axes: 0 for none to 1. `fine` adds the frayed edges.
fn cloud_at(body: PlanetBody, noise: texture_3d<f32>, wrap: sampler, at: vec3<f32>, fine: bool, level: f32) -> f32 {
    let r = length(at);
    let share = (r - body.clouds.x) / (body.clouds.y - body.clouds.x);
    if share <= 0.0 || share >= 1.0 {
        return 0.0;
    }
    let p = turned(body.cloud_turn, at) * (body.clouds.x / r);
    let size = body.clouds.w * CELLS;
    // Weather first, several clouds wide, then the clouds in it.
    let weather = textureSampleLevel(noise, wrap, p / (size * 3.7), level - 2.0).a;
    let base = textureSampleLevel(noise, wrap, p / size + vec3<f32>(0.31, 0.77, 0.13), level).a;
    var much = base * 0.62 + weather * 0.5 - 0.06;
    // Flat below, round on top.
    let shape = smoothstep(0.0, 0.18, share) * (1.0 - smoothstep(0.35, 1.0, share) * 0.55);
    much = much * mix(0.8, 1.0, shape);
    if fine {
        let q = turned(body.cloud_turn, at);
        let fray = textureSampleLevel(noise, wrap, q / (size * 0.17), level).a;
        let more = textureSampleLevel(noise, wrap, q / (size * 0.061), level).a;
        much -= (fray * 0.7 + more * 0.3 - 0.35) * 0.20 * (0.5 + share);
    }
    let edge = 1.0 - body.clouds.z;
    return smoothstep(edge * 0.62 + 0.13, edge * 0.62 + 0.30, much) * shape;
}

// The share of sunlight that gets past the clouds to a place under them.
fn cloud_shade(body: PlanetBody, noise: texture_3d<f32>, wrap: sampler, at: vec3<f32>) -> f32 {
    if body.cloud_color.a <= 0.0 {
        return 1.0;
    }
    let middle = mix(body.clouds.x, body.clouds.y, 0.35);
    let sun = to_star(body, at);
    let hit = in_ball(at, sun, middle);
    if hit.y <= 0.0 || length(at) > middle {
        return 1.0;
    }
    let there = at + sun * hit.y;
    let much = cloud_at(body, noise, wrap, there, false, 0.0);
    return 1.0 - 0.82 * saturate(much * body.cloud_color.a * 1.3);
}
