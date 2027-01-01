// What someone sees round a still hole, or in flat space, by following each
// pixel's light back to where it left.
//
// Lengths are in hole sizes and times in the seconds light takes over one, so
// light goes at 1 and the horizon is at 1. Space drifts toward the hole as in
// src/space/river.rs; a light path is stepped with the same equations.
//
// Everything is where and as it was when the light left it: `ago` counts back
// from now, and each thing's own clock comes from its own record.

// The view and then the scene, as src/space/view.rs packs them.
@group(0) @binding(0) var<storage, read> scene: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read_write> pixels: array<u32>;

const PLACES: u32 = 8u;
const PLACE_ROWS: u32 = 4u;
const SIGHTS: u32 = PLACES + 8u * PLACE_ROWS;
const SIGHT_ROWS: u32 = 21u;
const REST: u32 = SIGHTS + 24u * SIGHT_ROWS;
const NEVER: f32 = 1e30;

fn hash(p: vec3<u32>) -> vec3<f32> {
    var v = p * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3<u32>(16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3<f32>(v & vec3<u32>(0xffffffu)) / 16777216.0;
}

fn noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let s = f * f * (3.0 - 2.0 * f);
    let b = vec3<u32>(vec3<i32>(i) + 4096);
    var sum = 0.0;
    for (var n = 0u; n < 8u; n++) {
        let o = vec3<u32>(n & 1u, (n >> 1u) & 1u, n >> 2u);
        let w = mix(1.0 - s, s, vec3<f32>(o));
        sum += hash(b + o).x * w.x * w.y * w.z;
    }
    return sum;
}

// Planck's law at about 610, 550 and 465 nm, next to white at 6500 K, for a
// glow of `heat` kelvin that is 1 in green. `g` is how much quicker its light
// comes: a shifted glow is exactly the glow of a body `g` times as hot.
fn glow(heat: f32, g: f32) -> vec3<f32> {
    let x = vec3<f32>(23587.0, 26160.0, 30942.0);
    let white = exp(x / 6500.0) - 1.0;
    let here = white / max(exp(min(x / max(heat * g, 1.0), vec3<f32>(80.0))) - 1.0, vec3<f32>(1e-6));
    return here * (exp(x.y / heat) - 1.0) / white.y;
}

// Paint as it looks with its light shifted by `g`: each of the eye's three
// colors came from another one. Three colors stand in for the whole range,
// and past their ends the last one goes on.
fn paint(color: vec3<f32>, g: f32) -> vec3<f32> {
    let source = vec3<f32>(0.61, 0.55, 0.465) * g;
    let red = clamp((source - 0.55) / 0.06, vec3<f32>(0.0), vec3<f32>(1.0));
    let blue = clamp((0.55 - source) / 0.085, vec3<f32>(0.0), vec3<f32>(1.0));
    let kept = vec3<f32>(color.g) * (1.0 - red - blue) + color.r * red + color.b * blue;
    return kept * glow(5800.0, g) / glow(5800.0, 1.0);
}

// The fixed sky, the same from everywhere: stars, a band, and four marks that
// can be told apart.
fn sky(d: vec3<f32>, g: f32, pixel: f32) -> vec3<f32> {
    let much = scene[5].z;
    let seed = u32(scene[7].x);
    var color = vec3<f32>(0.0);
    let a = abs(d);
    var face = 0u;
    var uv = d.yz / a.x;
    if a.y >= a.x && a.y >= a.z {
        face = 2u;
        uv = d.xz / a.y;
    } else if a.z >= a.x {
        face = 4u;
        uv = d.xy / a.z;
    }
    let way = select(d.x, select(d.z, d.y, face == 2u), face != 0u);
    face += select(0u, 1u, way < 0.0);
    for (var layer = 0u; layer < 3u; layer++) {
        let many = f32(18u << layer);
        let at = (uv * 0.5 + 0.5) * many;
        let cell = floor(at);
        let id = vec3<u32>(vec2<u32>(cell), face + 8u * layer + 64u * seed);
        let r = hash(id);
        let q = hash(id + vec3<u32>(7919u, 104729u, 0u));
        let star = (cell + 0.2 + 0.6 * r.xy) / many * 2.0 - 1.0;
        let off = (uv - star) / (1.0 + dot(star, star));
        let wide = max(0.0011, pixel * 0.7);
        let near = exp(-dot(off, off) * (1.0 + dot(star, star)) / (wide * wide));
        // Few bright ones and many faint, most cells empty.
        let bright = select(0.0, pow(r.z, 24.0) * 7.0 / f32(1u << layer) + 0.12, r.z > 0.8) * (0.0011 * 0.0011) / (wide * wide);
        color += glow(3000.0 + 11000.0 * q.x * q.x, g) * near * bright * much;
    }
    // A band of far stars with dust in it.
    let pole = vec3<f32>(0.36, 0.8, 0.48);
    let high = dot(d, pole);
    let cloud = noise(d * 5.0) * 0.6 + noise(d * 13.0) * 0.4;
    let band = exp(-high * high * 28.0) * smoothstep(0.25, 0.8, cloud);
    color += glow(4600.0, g) * band * 0.035 * much;
    // A spiral toward +x, a green ring toward -z, a red giant toward -x, and
    // a blue pair up at +z.
    let spiral = d - vec3<f32>(0.9578, 0.1916, 0.2147) * dot(d, vec3<f32>(0.9578, 0.1916, 0.2147));
    if d.x > 0.0 {
        let q = vec2<f32>(dot(spiral, vec3<f32>(-0.2188, 0.0, 0.9758)), dot(spiral, vec3<f32>(0.187, -0.9815, 0.0419)) * 2.0);
        let r = length(q);
        let arms = 0.5 + 0.5 * cos(2.0 * atan2(q.y, q.x) + 9.0 * log(r + 0.01));
        color += glow(5200.0, g) * (exp(-r * 9.0) * (0.15 + 0.85 * arms) * 0.5 + exp(-r * 60.0) * 1.5) * much;
    }
    let ring = acos(clamp(dot(d, vec3<f32>(-0.0995, 0.2985, -0.9492)), -1.0, 1.0));
    color += paint(vec3<f32>(0.15, 1.0, 0.55), g) * exp(-pow((ring - 0.10) / 0.018, 2.0)) * 0.5 * much;
    let giant = acos(clamp(dot(d, vec3<f32>(-0.9701, 0.2425, 0.0)), -1.0, 1.0));
    color += glow(3100.0, g) * (1.0 - smoothstep(0.024, 0.024 + pixel, giant)) * 2.5 * much;
    for (var n = 0u; n < 2u; n++) {
        let twin = normalize(vec3<f32>(-0.12 + 0.07 * f32(n), 0.55, 0.83));
        let off = acos(clamp(dot(d, twin), -1.0, 1.0));
        color += glow(14000.0, g) * exp(-pow(off / max(0.008, pixel), 2.0)) * 3.0 * much;
    }
    if scene[5].w > 0.5 {
        // Lines every 15 degrees, for reading angles off.
        let turn = vec2<f32>(atan2(d.z, d.x) * length(d.xz), asin(clamp(d.y, -1.0, 1.0)));
        let every = vec2<f32>(0.2617994 * max(length(d.xz), 1e-3), 0.2617994);
        let near = abs(turn - every * round(turn / every));
        let line = 1.0 - smoothstep(0.0, max(0.003, pixel * 1.2), min(near.x, near.y));
        color += paint(vec3<f32>(0.2, 0.5, 0.9), g) * line * 0.35;
    }
    return color;
}

struct Centre {
    x: vec3<f32>,
    v: vec3<f32>,
    // Its clock then, from what it reads now.
    own: f32,
}

// Where a place was, `ago` back.
fn centre(place: u32, ago: f32) -> Centre {
    let base = PLACES + place * PLACE_ROWS;
    let a = scene[base];
    let b = scene[base + 1u];
    let c = scene[base + 2u];
    let d = scene[base + 3u];
    var out = Centre(a.xyz, vec3<f32>(0.0), -d.x * ago);
    if a.w == 1.0 {
        let turn = -b.w * ago;
        let arm = c.xyz * cos(turn) + cross(b.xyz, c.xyz) * sin(turn) + b.xyz * dot(b.xyz, c.xyz) * (1.0 - cos(turn));
        out.x = a.xyz + arm;
        out.v = cross(b.xyz, arm) * b.w;
    } else if a.w == 2.0 {
        // The track runs from the oldest to now.
        let first = u32(d.z);
        let count = u32(d.w);
        var low = 0u;
        var high = count - 1u;
        for (var n = 0u; n < 8u; n++) {
            let middle = (low + high + 1u) / 2u;
            if low < high {
                if scene[first + middle * 2u].w <= -ago {
                    low = middle;
                } else {
                    high = middle - 1u;
                }
            }
        }
        let k = first + min(low, count - 2u) * 2u;
        let p = scene[k];
        let q = scene[k + 2u];
        let long = max(q.w - p.w, 1e-9);
        let s = clamp((-ago - p.w) / long, 0.0, 1.0);
        let vp = scene[k + 1u];
        let vq = scene[k + 3u];
        let s2 = s * s;
        let s3 = s2 * s;
        out.x = p.xyz * (2.0 * s3 - 3.0 * s2 + 1.0) + vp.xyz * (s3 - 2.0 * s2 + s) * long
            + q.xyz * (3.0 * s2 - 2.0 * s3) + vq.xyz * (s3 - s2) * long;
        out.v = mix(vp.xyz, vq.xyz, s);
        out.own = mix(vp.w, vq.w, s);
        // Before its track it was held where the track starts, for a while.
        if -ago < scene[first].w {
            out.v = vec3<f32>(0.0);
            out.own = scene[first + 1u].w - d.x * (scene[first].w + ago);
        }
    }
    return out;
}

fn river(x: vec3<f32>) -> vec3<f32> {
    if scene[5].x == 0.0 {
        return vec3<f32>(0.0);
    }
    let r2 = dot(x, x);
    return -x * pow(r2, -0.75);
}

// What a process read on its place's clock: its stage and how far through.
// Negative where the record doesn't go back to it.
// Its share of full comes along.
fn stage(first: u32, count: u32, own: f32) -> vec2<f32> {
    if count == 0u {
        return vec2<f32>(0.0, 1.0);
    }
    var low = 0u;
    var high = count - 1u;
    for (var n = 0u; n < 7u; n++) {
        let middle = (low + high + 1u) / 2u;
        if low < high {
            if scene[first + middle].x <= own {
                low = middle;
            } else {
                high = middle - 1u;
            }
        }
    }
    let piece = scene[first + low];
    if own < piece.x {
        return vec2<f32>(-1.0, 1.0);
    }
    return vec2<f32>(piece.y + piece.z * (own - piece.x), piece.w);
}

struct Hit {
    far: f32,
    // Which sight, or none at the count of them.
    sight: u32,
    normal: vec3<f32>,
    at: vec3<f32>,
    value: f32,
    own: f32,
    known: bool,
}

fn ball(a: vec3<f32>, b: vec3<f32>, half: vec3<f32>) -> vec4<f32> {
    let p = a / half;
    let q = b / half;
    let qq = dot(q, q);
    let m = dot(p, q);
    let n = m * m - qq * (dot(p, p) - 1.0);
    if n < 0.0 {
        return vec4<f32>(NEVER);
    }
    let s = (-m - sqrt(n)) / qq;
    return vec4<f32>(select(NEVER, s, s >= 0.0), normalize((p + q * s) / half));
}

fn slab(a: vec3<f32>, b: vec3<f32>, half: vec3<f32>) -> vec4<f32> {
    let m = 1.0 / select(b, vec3<f32>(1e-12), abs(b) < vec3<f32>(1e-12));
    let near = -a * m - abs(m) * half;
    let far = -a * m + abs(m) * half;
    let s = max(near.x, max(near.y, near.z));
    if s < 0.0 || s > min(far.x, min(far.y, far.z)) {
        return vec4<f32>(NEVER);
    }
    let side = step(vec3<f32>(s), near);
    return vec4<f32>(s, normalize(-sign(b) * side));
}

// A flat ring, a tenth of its width thin, open to three quarters.
fn hoop(a: vec3<f32>, b: vec3<f32>, half: vec3<f32>, axis: u32) -> vec4<f32> {
    if abs(b[axis]) < 1e-12 {
        return vec4<f32>(NEVER);
    }
    let s = -a[axis] / b[axis];
    let p = (a + b * s) / half;
    var q = p;
    q[axis] = 0.0;
    let r = length(q);
    if s < 0.0 || r > 1.0 || r < 0.75 {
        return vec4<f32>(NEVER);
    }
    var normal = vec3<f32>(0.0);
    normal[axis] = -sign(b[axis]);
    return vec4<f32>(s, normal);
}

// The nearest thing at `place` on the straight piece of path from `from`
// along `way`, which takes `time` to go its length of `long`.
fn meet(place: u32, source: vec3<f32>, way: vec3<f32>, long: f32, ago: f32, time: f32, when: f32, best: Hit) -> Hit {
    var out = best;
    let base = PLACES + place * PLACE_ROWS;
    let ends = scene[base + 3u];
    if scene[base].w == 2.0 {
        // One that went in is nowhere out here any more.
        let last = scene[u32(ends.z) + 2u * u32(ends.w) - 2u].w;
        if last < -1e-4 && -when > last {
            return out;
        }
    }
    let at = centre(place, when);
    // Where the path is next to the place, both going.
    var a = source - at.x - at.v * (when - ago);
    var b = way + at.v * (time / long);
    let on = at.v - river(at.x);
    let stretch = 1.0 / sqrt(max(1.0 - dot(on, on), 1e-6));
    if dot(on, on) > 1e-12 {
        // In the place's own frame it isn't flattened, by its speed or by
        // keeping still where space flows past it.
        let u = normalize(on);
        a += u * dot(a, u) * (stretch - 1.0);
        b += u * dot(b, u) * (stretch - 1.0);
    }
    let round = scene[base + 2u].w;
    let bb = dot(b, b);
    let nearest = clamp(-dot(a, b) / bb, 0.0, best.far);
    let miss = a + b * nearest;
    if dot(miss, miss) > round * round {
        return out;
    }
    let count = u32(scene[6].w);
    for (var n = 0u; n < 24u; n++) {
        let row = SIGHTS + n * SIGHT_ROWS;
        if n >= count || u32(scene[row].w) != place || scene[row + 3u].w > 0.5 {
            continue;
        }
        let kind = u32(scene[row + 1u].w);
        let process = scene[row + 4u];
        let read = stage(u32(process.x), u32(process.y), at.own);
        let value = read.x;
        var offset = scene[row].xyz;
        var half = scene[row + 1u].xyz;
        let now = u32(max(value, 0.0));
        let part = max(value, 0.0) - f32(now);
        if process.z > 0.5 {
            let most = max(process.w - 1.0, 1.0);
            let share = select(value / most, read.y, process.z > 1.5);
            let size = mix(0.15, 1.0, clamp(share, 0.0, 1.0));
            // It grows from the ground up.
            offset.y += half.y * (size - 1.0);
            half *= size;
        }
        let spot = scene[row + 13u + min(now, 7u)];
        if spot.w > 0.5 {
            // It walks over in the first part of each stage.
            let count = u32(process.w);
            let last = scene[row + 13u + min((now + count - 1u) % max(count, 1u), 7u)];
            offset += mix(select(spot.xyz, last.xyz, last.w > 0.5), spot.xyz, smoothstep(0.0, 0.2, part));
        }
        let p = a - offset;
        let shape = kind & 3u;
        let axis = (kind >> 2u) & 3u;
        var found = vec4<f32>(NEVER);
        if shape == 0u {
            found = ball(p, b, half);
        } else if shape == 1u {
            found = slab(p, b, half);
        } else {
            found = hoop(p, b, half, axis);
        }
        if found.x < out.far {
            // Its clock and what went on right as the light left.
            let left = ago + time * found.x / long;
            let own = at.own + (when - left) * scene[7].z / stretch;
            let then = stage(u32(process.x), u32(process.y), own).x;
            let known = left <= scene[base + 3u].y && then >= 0.0;
            out = Hit(found.x, n, found.yzw, (p + b * found.x) / half, then, own, known);
        }
    }
    return out;
}

// A surface as it was when the light left, `g` already in.
fn surface(hit: Hit, g: f32) -> vec3<f32> {
    let row = SIGHTS + hit.sight * SIGHT_ROWS;
    if !hit.known {
        // No record of it then: hatched, and never a guess at what it was.
        let stripe = fract((hit.at.x + hit.at.y + hit.at.z) * 3.0);
        return vec3<f32>(0.16, 0.10, 0.22) * select(0.35, 1.0, stripe < 0.5);
    }
    var color = scene[row + 2u].rgb;
    let now = min(u32(max(hit.value, 0.0)), 7u);
    let staged = scene[row + 5u + now];
    if staged.w > 0.5 {
        color = staged.rgb;
    }
    if (u32(scene[row + 1u].w) & 16u) != 0u {
        let q = hit.at;
        let band = select(0.0, 1.0, fract(q.y * 2.5) < 0.5) + select(0.0, 1.0, fract(atan2(q.z, q.x) * 1.9099) < 0.5);
        color *= select(0.45, 1.0, band == 1.0);
    }
    let blink = scene[row + 3u];
    var lit = scene[row + 2u].w;
    if blink.x > 0.0 {
        let phase = fract((hit.own + blink.z) / blink.x);
        lit = select(0.06, lit, phase < blink.y);
    }
    let sun = normalize(vec3<f32>(0.5, 0.75, 0.45));
    let light = 0.35 + 0.65 * max(dot(hit.normal, sun), 0.0);
    return paint(color, g) * light * lit;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<u32>(u32(scene[6].x), u32(scene[6].y));
    if id.x >= size.x || id.y >= size.y {
        return;
    }
    let at = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size) * 2.0 - 1.0;
    let look = normalize(scene[3].xyz + scene[1].xyz * at.x - scene[2].xyz * at.y);
    let pixel = 2.0 * length(scene[2].xyz) / f32(size.y);
    let mode = u32(scene[1].w);
    let hole = scene[5].x > 0.0;
    let places = u32(scene[6].z);

    // The light that comes along `look`, as measured aboard with strength 1,
    // taken to the water's frame.
    let u = scene[4].xyz;
    let aboard = -look;
    let along = dot(u, aboard);
    let p0 = aboard + u * (along / (scene[4].w + 1.0) + 1.0);

    var x = scene[0].xyz;
    var p = p0;
    var ago = 0.0;
    var hit = Hit(NEVER, 99u, vec3<f32>(0.0), vec3<f32>(0.0), 0.0, 0.0, false);
    var out = -normalize(p);
    var dark = false;
    var done = false;
    if !hole {
        for (var n = 0u; n < 8u; n++) {
            if n < places {
                // When light from it would have left, by going there and back
                // over it a few times.
                var when = length(centre(n, 0.0).x - x);
                for (var i = 0u; i < 6u; i++) {
                    when = length(centre(n, when).x - x);
                }
                hit = meet(n, x, out, 1.0, 0.0, 1.0, when, hit);
            }
        }
        ago = hit.far;
        done = true;
    }
    let start = length(x);
    let cut = 1.0 + 0.01 * clamp(start - 1.0, 0.02, 1.0);
    let away = max(400.0, scene[5].y * 1.5);
    for (var n = 0u; n < 300u; n++) {
        if done {
            continue;
        }
        let r = length(x);
        if r < cut {
            dark = true;
            done = true;
            continue;
        }
        let v0 = p / length(p) + river(x);
        if r > away && dot(v0, x) < 0.0 {
            done = true;
            continue;
        }
        let h = -0.1 * r * (1.0 + 0.1 * clamp(r - 30.0, 0.0, 20.0));
        // Runge and Kutta's four looks, going back.
        let k1 = v0;
        let l1 = tide(x, p);
        let x2 = x + k1 * (h * 0.5);
        let p2 = p + l1 * (h * 0.5);
        let k2 = p2 / length(p2) + river(x2);
        let l2 = tide(x2, p2);
        let x3 = x + k2 * (h * 0.5);
        let p3 = p + l2 * (h * 0.5);
        let k3 = p3 / length(p3) + river(x3);
        let l3 = tide(x3, p3);
        let x4 = x + k3 * h;
        let p4 = p + l3 * h;
        let k4 = p4 / length(p4) + river(x4);
        let l4 = tide(x4, p4);
        let next = x + (k1 + 2.0 * (k2 + k3) + k4) * (h / 6.0);
        let turned = p + (l1 + 2.0 * (l2 + l3) + l4) * (h / 6.0);
        let gap = next - x;
        let long = length(gap);
        hit.far = long;
        for (var m = 0u; m < 8u; m++) {
            if m < places {
                hit = meet(m, x, gap / long, long, ago, -h, ago - 0.5 * h, hit);
            }
        }
        if hit.sight < 99u {
            let part = hit.far / long;
            let s2 = part * part;
            let s3 = s2 * part;
            p = p * (2.0 * s3 - 3.0 * s2 + 1.0) + l1 * (s3 - 2.0 * s2 + part) * h
                + turned * (3.0 * s2 - 2.0 * s3) + tide(next, turned) * (s3 - s2) * h;
            x = x + gap * part;
            ago -= h * part;
            done = true;
            continue;
        }
        x = next;
        p = turned;
        ago -= h;
    }
    if !done {
        // It went round and round: as good as caught.
        dark = true;
    }

    // How much quicker it comes than it left.
    var g = 1.0;
    if hit.sight < 99u {
        // How it went right then, past the water there.
        let then = centre(u32(scene[SIGHTS + hit.sight * SIGHT_ROWS].w), ago);
        let on = then.v - river(then.x);
        let theirs = 1.0 / sqrt(max(1.0 - dot(on, on), 1e-6));
        g = 1.0 / max(theirs * (length(p) - dot(on, p)), 1e-6);
    } else if !dark {
        let kept = length(p) + dot(p, river(x));
        g = 1.0 / max(kept, 1e-6);
        if hole {
            // The way it came from as someone holding still out there sees it.
            let r = length(x);
            let e = x / r;
            let drift = sqrt(1.0 / r);
            let inward = dot(p, e) / kept;
            let still = e * (inward * (1.0 - drift * drift) - drift)
                + (p / kept - e * inward) * sqrt(1.0 - drift * drift);
            out = -normalize(still);
        }
    }

    let slot = (id.y * size.x + id.x) * 2u;
    if mode == 0u {
        var color = vec3<f32>(0.0);
        if hit.sight < 99u {
            color = surface(hit, g);
        } else if !dark {
            color = sky(out, g, pixel);
        }
        // Evened out, light that comes quicker keeps its color but not its
        // extra brightness.
        if scene[7].y > 0.5 && g > 1.0 {
            color /= g * g * g;
        }
        color = clamp(color, vec3<f32>(0.0), vec3<f32>(60000.0));
        // Nine bits a color and a shared exponent, as a backdrop takes them.
        let most = max(color.r, max(color.g, max(color.b, 1e-7)));
        let exponent = clamp(floor(log2(most)) + 16.0, 0.0, 31.0);
        let bits = vec3<u32>(min(color * exp2(24.0 - exponent) + 0.5, vec3<f32>(511.0)));
        pixels[id.y * size.x + id.x] =
            bits.r | (bits.g << 9u) | (bits.b << 18u) | (u32(exponent) << 27u);
    } else if mode == 1u {
        pixels[slot] = bitcast<u32>(out.x);
        pixels[slot + 1u] = bitcast<u32>(out.y);
    } else if mode == 2u {
        // 0 for the sky, 1 for dark, 2 and up for what was hit.
        let what = select(select(0.0, 1.0, dark), 2.0 + f32(hit.sight), hit.sight < 99u);
        pixels[slot] = bitcast<u32>(out.z);
        pixels[slot + 1u] = bitcast<u32>(what);
    } else {
        pixels[slot] = bitcast<u32>(g);
        pixels[slot + 1u] = bitcast<u32>(select(ago, hit.own, mode == 4u));
    }
}

// How a momentum turns as the river shears it.
fn tide(x: vec3<f32>, p: vec3<f32>) -> vec3<f32> {
    let r2 = dot(x, x);
    let k = pow(r2, -0.75);
    return p * k - x * (1.5 * k * dot(p, x) / r2);
}
