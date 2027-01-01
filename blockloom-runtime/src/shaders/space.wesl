// Draws solids in space that curves in every direction, as an eye in it sees
// them.
//
// A point is four numbers in the eye's own frame. Lines of sight from the eye
// are straight where it is drawn at xyz / w, and so is every other straight
// line, so triangles cover exactly the pixels they should and the hardware
// clips and sorts them right. Nothing here bends a flat picture.

import bevy_pbr::render::{mesh_functions::get_tag, mesh_view_bindings::view};

// Depth alone goes first, so that only what shows is ever lit.
@if(PREPASS_PIPELINE)
import bevy_pbr::prepass::io::{Vertex, decompress_vertex};
@if(!PREPASS_PIPELINE)
import bevy_pbr::render::forward_io::{Vertex, decompress_vertex, FragmentOutput};

@if(TONEMAP_IN_SHADER && !PREPASS_PIPELINE)
import bevy_core_pipeline::tonemapping::tone_mapping;

const PI: f32 = 3.14159265;

struct Lamp {
    // Where it is, or the direction of a sun.
    at: vec4<f32>,
    // Its color times how strong it is, and metres it reaches.
    color: vec4<f32>,
    // The way a spot points, where it is.
    aim: vec4<f32>,
    // Kind (0 point, 1 spot, 2 sun), cosine of a spot's rim, one over how
    // much its cosine gains to full, how big it is.
    shape: vec4<f32>,
    // First and count of what throws its shadows.
    shades: vec4<u32>,
}

struct Space {
    // -1, 0 or 1 for how it curves, metres to its unit, the near end of
    // sight in units, and how deep the sphere's depth goes.
    shape: vec4<f32>,
    // Metres anyone sees, haze for each metre, lamps, unused.
    sight: vec4<f32>,
    // The way the scene's height grows, as a direction in the space around.
    up: vec4<f32>,
    background: vec4<f32>,
    ambient: vec4<f32>,
    lamps: array<Lamp, 16>,
}

struct Object {
    // From its own place to the eye's.
    place: mat4x4<f32>,
    // From its mesh to metres about its middle.
    own: mat4x4<f32>,
    tint: vec4<f32>,
    // Texture scale X/Y and offset X/Y.
    uv: vec4<f32>,
    // Half its size in metres; for what is round, half its straight part is y.
    half: vec4<f32>,
    // Kind (0 a block, 1 round about a line, 2 anything small), 1 where its
    // texture repeats by the metre, 1 or -1 for the near sight of it or the
    // one past the far end of a sphere, the texture's turn.
    kind: vec4<f32>,
}

struct Shade {
    // From the eye's place to its own.
    place: mat4x4<f32>,
    // How far its faces are drawn from its middle, and 0 for a block; or the
    // cosine of its size for a ball, half its straight part, and 1.
    half: vec4<f32>,
}

struct Surface {
    color: vec4<f32>,
    emissive: vec4<f32>,
    // Roughness, metalness, how much is reflected, normal strength.
    feel: vec4<f32>,
    // 1 for each picture there is: normal, roughness and metal, hollows, glow.
    maps: vec4<f32>,
    // For pictures laid on by the metre: repeats a metre, and where they start.
    lie: vec4<f32>,
    // Whether they are, and how far they are turned.
    how: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> surface: Surface;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var color_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var color_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var normal_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var feel_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var hollow_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var glow_map: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(10) var<storage, read> space: Space;
@group(constants::MATERIAL_BIND_GROUP) @binding(11) var<storage, read> objects: array<Object>;
@group(constants::MATERIAL_BIND_GROUP) @binding(12) var<storage, read> shades: array<Shade>;
// For each picture and lamp, a bit for each shade that can come between.
@group(constants::MATERIAL_BIND_GROUP) @binding(13) var<storage, read> between: array<array<vec4<u32>, 16>>;

@if(!PREPASS_PIPELINE)
struct Seen {
    @invariant @builtin(position) clip: vec4<f32>,
    // In the eye's frame and in the object's own, both to be drawn straight.
    @location(0) eye: vec4<f32>,
    @location(1) own: vec4<f32>,
    @location(2) normal: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) face: vec3<f32>,
    @location(5) @interpolate(flat) tag: u32,
}

fn sn(d: f32) -> f32 {
    let k = space.shape.x;
    return select(select(d, sin(d), k > 0.0), sinh(d), k < 0.0);
}

fn cs(d: f32) -> f32 {
    let k = space.shape.x;
    return select(select(1.0, cos(d), k > 0.0), cosh(d), k < 0.0);
}

fn measure(a: vec4<f32>, b: vec4<f32>) -> f32 {
    return dot(a.xyz, b.xyz) + space.shape.x * a.w * b.w;
}

// The tangent at `p` of the straight way to `q`; as long as the sine of it.
fn toward(p: vec4<f32>, q: vec4<f32>) -> vec4<f32> {
    let k = space.shape.x;
    if (k == 0.0) {
        return vec4<f32>(q.xyz - p.xyz * q.w, 0.0);
    }
    return q - k * measure(q, p) * p;
}

fn long(v: vec4<f32>) -> f32 {
    return sqrt(max(measure(v, v), 0.0));
}

fn settled(x: vec4<f32>) -> vec4<f32> {
    if (space.shape.x == 0.0) {
        return x / x.w;
    }
    return x / sqrt(abs(measure(x, x)));
}

// Where a straight way from the middle leads, metres.
fn out_to(v: vec3<f32>) -> vec4<f32> {
    let d = length(v) / space.shape.y;
    let s = select(1.0 / space.shape.y, sn(d) / max(length(v), 1e-9), d > 1e-5);
    return vec4<f32>(v * s, cs(d));
}

// Where a spot of a mesh is in its object's own place, drawn straight, and
// which way its face looks there.
struct Laid {
    own: vec4<f32>,
    normal: vec4<f32>,
}

fn laid(it: Object, position: vec3<f32>, face: vec3<f32>) -> Laid {
    let k = space.shape.x;
    let r = space.shape.y;
    let at = (it.own * vec4<f32>(position, 1.0)).xyz;
    var out: Laid;
    if (it.kind.x < 0.5) {
        // A block's faces are flat in the space itself.
        let d = at / r;
        var t = d;
        if (k < 0.0) { t = tanh(d); }
        if (k > 0.0) { t = tan(d); }
        out.own = vec4<f32>(t, 1.0);
        let a = dot(at, face) / r;
        out.normal = vec4<f32>(face * cs(a), -k * sn(a));
        return out;
    }
    // Along its line first, then out from there.
    let y = clamp(at.y, -it.half.y, it.half.y) * step(0.5, 1.5 - it.kind.x);
    let u = at - vec3<f32>(0.0, y, 0.0);
    let p = out_to(u);
    // The way a direction at the middle points once it is taken out there.
    let d = length(u) / r;
    let w = select(vec3<f32>(0.0), u / max(length(u), 1e-9), d > 1e-6);
    let off = dot(w, face);
    let q = vec4<f32>(face + w * off * (cs(d) - 1.0), -k * off * sn(d));
    let s = sn(y / r);
    let c = cs(y / r);
    let own = vec4<f32>(p.x, p.y * c + p.w * s, p.z, p.w * c - k * p.y * s);
    let normal = vec4<f32>(q.x, q.y * c + q.w * s, q.z, q.w * c - k * q.y * s);
    out.normal = normal / own.w;
    out.own = own / own.w;
    return out;
}

// The far sight of a thing on a sphere is the near sight of the spot opposite
// it.
fn clip_of(it: Object, eye: vec4<f32>) -> vec4<f32> {
    let x = eye * it.kind.z;
    let flat_clip = view.clip_from_view * vec4<f32>(x.xyz, 0.0);
    let deep = -x.z;
    var z = space.shape.z * x.w;
    if (space.shape.x > 0.0) {
        let half = select(0.25, 0.75, it.kind.z > 0.0);
        z = half * deep + 0.25 * space.shape.w * x.w;
    }
    return vec4<f32>(flat_clip.xy, z, deep);
}

@if(PREPASS_PIPELINE)
struct Deep {
    @invariant @builtin(position) clip: vec4<f32>,
}

@if(PREPASS_PIPELINE)
@vertex
fn vertex(vertex_in: Vertex) -> Deep {
    let v = decompress_vertex(vertex_in, vertex_in.instance_index);
    let it = objects[get_tag(v.instance_index)];
    var out: Deep;
    out.clip = clip_of(it, it.place * laid(it, v.position, vec3<f32>(0.0, 1.0, 0.0)).own);
    return out;
}

@if(!PREPASS_PIPELINE)
@vertex
fn vertex(vertex_in: Vertex) -> Seen {
    let v = decompress_vertex(vertex_in, vertex_in.instance_index);
    let tag = get_tag(v.instance_index);
    let it = objects[tag];
    var face = vec3<f32>(0.0, 1.0, 0.0);
    @if(VERTEX_NORMALS) {
        // Scale shrinks a normal where it stretches the solid.
        let m = mat3x3<f32>(it.own[0].xyz, it.own[1].xyz, it.own[2].xyz);
        let cof = mat3x3<f32>(cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1]));
        face = normalize(cof * v.normal);
    }
    let at = laid(it, v.position, face);
    var out: Seen;
    out.eye = it.place * at.own;
    out.own = at.own;
    out.normal = it.place * at.normal;
    out.face = face;
    out.tag = tag;
    @if(VERTEX_UVS_A) {
        out.uv = v.uv;
    }
    @if(!VERTEX_UVS_A) {
        out.uv = vec2<f32>(0.0);
    }
    out.clip = clip_of(it, out.eye);
    return out;
}

// How much of a lamp comes through to `p`, by what lies on the straight way.
// A way is every mix of its two ends, so a block cuts it at six exact spots.
fn open_to(lamp: Lamp, can: vec4<u32>, p: vec4<f32>) -> f32 {
    for (var at = 0u; at * 32u < lamp.shades.y; at++) {
    for (var left = can[at]; left != 0u; left &= left - 1u) {
        let it = shades[lamp.shades.x + at * 32u + firstTrailingBit(left)];
        let a = it.place * p;
        let b = it.place * lamp.at;
        if (it.half.w < 0.5) {
            var start = 0.0;
            var to = 1.0;
            let lo = it.half.xyz * a.w;
            let hi = it.half.xyz * b.w;
            // Both ends off the same side: the whole way is, and most are so.
            if (any((a.xyz > lo) & (b.xyz > hi)) || any((-a.xyz > lo) & (-b.xyz > hi))) { continue; }
            for (var j = 0; j < 3; j++) {
                for (var side = -1.0; side < 1.5; side += 2.0) {
                    let fa = lo[j] - side * a[j];
                    let fb = hi[j] - side * b[j];
                    let step = fb - fa;
                    if (abs(step) < 1e-12) {
                        if (fa < 0.0) { start = 2.0; }
                    } else if (step > 0.0) {
                        start = max(start, -fa / step);
                    } else {
                        to = min(to, -fa / step);
                    }
                }
            }
            if (start < to) { return 0.0; }
        } else {
            let way = b - a;
            for (var j = 0; j < 4; j++) {
                // Balls along its line.
                let y = (f32(j) / 1.5 - 1.0) * it.half.y;
                let c = vec4<f32>(0.0, sn(y), 0.0, cs(y));
                let k = space.shape.x;
                if (k == 0.0) {
                    let over = a.xyz - c.xyz;
                    let s = clamp(-dot(over, way.xyz) / max(dot(way.xyz, way.xyz), 1e-12), 0.0, 1.0);
                    if (length(over + way.xyz * s) < it.half.x) { return 0.0; }
                } else {
                    let ca = k * measure(a, c);
                    let cb = k * measure(way, c);
                    let aa = measure(a, a);
                    let ab = measure(a, way);
                    let bb = measure(way, way);
                    let s = clamp((ca * ab - cb * aa) / min_far(cb * ab - ca * bb), 0.0, 1.0);
                    let at = a + way * s;
                    let near = k * measure(at, c) / sqrt(abs(measure(at, at)));
                    if (k * near > k * it.half.x) { return 0.0; }
                }
                if (it.half.y == 0.0) { break; }
            }
        }
    }
    }
    return 1.0;
}

fn min_far(v: f32) -> f32 {
    return select(min(v, -1e-20), max(v, 1e-20), v >= 0.0);
}

struct Finish {
    color: vec3<f32>,
    shine: vec3<f32>,
    rough: f32,
}

// What a surface sends to the eye of light from one direction.
fn lit(it: Finish, n: vec4<f32>, v: vec4<f32>, l: vec4<f32>) -> vec3<f32> {
    let nl = max(measure(n, l), 0.0);
    let nv = max(measure(n, v), 1e-3);
    let h = (l + v) / max(long(l + v), 1e-4);
    let nh = max(measure(n, h), 0.0);
    let vh = max(measure(v, h), 0.0);
    let a = it.rough * it.rough;
    let a2 = a * a;
    let f = nh * nh * (a2 - 1.0) + 1.0;
    let d = a2 / (PI * f * f);
    let g = 0.5 / mix(2.0 * nl * nv, nl + nv, a);
    let fresnel = it.shine + (1.0 - it.shine) * pow(1.0 - vh, 5.0);
    return (it.color / PI * (1.0 - fresnel) + d * g * fresnel) * nl;
}

@if(!PREPASS_PIPELINE)
@fragment
fn fragment(in: Seen) -> FragmentOutput {
    let it = objects[in.tag];
    let k = space.shape.x;
    let r = space.shape.y;
    let p = settled(in.eye);
    let eye = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    let back = toward(p, eye);
    let sine = long(back);
    var far = sine;
    if (k < 0.0) { far = asinh(sine); }
    if (k > 0.0) { far = atan2(sine, p.w); }
    if (it.kind.z < 0.0) { far = 2.0 * PI - far; }
    far *= r;
    let v = back / max(sine, 1e-6) * it.kind.z;
    // A direction at the spot, whatever drawing it straight did to it.
    var n = in.normal;
    if (k != 0.0) { n = n - k * measure(n, p) * p; } else { n.w = 0.0; }
    n = n / max(long(n), 1e-9);
    // The surface's own side, without the bumps its picture gives it.
    let side = n;

    // Textures lie on a block by the metre along its own axes.
    var uv = in.uv;
    var along = vec3<f32>(1.0, 0.0, 0.0);
    var down = vec3<f32>(0.0, -1.0, 0.0);
    let metric = surface.how.x > 0.5;
    if (it.kind.x < 0.5 || metric) {
        let t = in.own.xyz / in.own.w;
        var m = t;
        // Round things are small: how long a line looks drawn straight is
        // near enough how long it is.
        if (it.kind.x > 0.5) { m = t; } else if (k < 0.0) { m = atanh(clamp(t, vec3<f32>(-0.9999999), vec3<f32>(0.9999999))); }
        if (it.kind.x < 0.5 && k > 0.0) { m = atan(t); }
        m *= r;
        let a = abs(in.face);
        if (a.x >= max(a.y, a.z)) {
            along = vec3<f32>(0.0, 0.0, -sign(in.face.x));
        } else if (a.y >= a.z) {
            down = vec3<f32>(0.0, 0.0, sign(in.face.y));
        } else {
            along = vec3<f32>(sign(in.face.z), 0.0, 0.0);
        }
        uv = vec2<f32>(dot(m, along), dot(m, down));
        let size = 2.0 * vec2<f32>(dot(it.half.xyz, abs(along)), dot(it.half.xyz, abs(down)));
        if (!metric) {
            uv += size * 0.5;
            if (it.kind.y < 0.5) { uv /= max(size, vec2<f32>(1e-6)); }
        }
    }
    let scaled = uv * it.uv.xy * surface.lie.xy;
    let c = cos(it.kind.w + surface.how.y);
    let s = sin(it.kind.w + surface.how.y);
    uv = vec2<f32>(scaled.x * c - scaled.y * s, scaled.x * s + scaled.y * c) + it.uv.zw + surface.lie.zw;

    let paint = textureSample(color_map, color_sampler, uv) * surface.color * it.tint;
    let feel = textureSample(feel_map, color_sampler, uv);
    let bump = textureSample(normal_map, color_sampler, uv);
    let hollow = textureSample(hollow_map, color_sampler, uv).r;
    let glow = textureSample(glow_map, color_sampler, uv).rgb;
    if (surface.maps.x > 0.5 && it.kind.x < 0.5) {
        let b = vec3<f32>(bump.xy * 2.0 - 1.0, 0.0);
        let up = sqrt(max(1.0 - dot(b.xy, b.xy), 0.0));
        var t = it.place * vec4<f32>(along, 0.0);
        var d = it.place * vec4<f32>(-down, 0.0);
        if (k != 0.0) {
            t = t - k * measure(t, p) * p;
            d = d - k * measure(d, p) * p;
        }
        t = t - measure(t, n) * n;
        t = t / max(long(t), 1e-9);
        d = d - measure(d, n) * n - measure(d, t) * t;
        d = d / max(long(d), 1e-9);
        n = t * b.x * surface.feel.w + d * b.y * surface.feel.w + n * up;
        n = n / max(long(n), 1e-9);
    }

    var metal = surface.feel.y;
    var finish: Finish;
    finish.rough = surface.feel.x;
    if (surface.maps.y > 0.5) {
        metal *= feel.b;
        finish.rough *= feel.g;
    }
    finish.rough = clamp(finish.rough, 0.06, 1.0);
    finish.color = paint.rgb * (1.0 - metal);
    finish.shine = mix(vec3<f32>(0.16 * surface.feel.z * surface.feel.z), paint.rgb, metal);

    // Light from all round, a little more from over the scene's level.
    var over = space.up;
    if (k != 0.0) { over = over - k * measure(over, p) * p; }
    let lean = measure(n, over) / max(long(over), 1e-4);
    let open = mix(1.0, hollow, surface.maps.z);
    var light = space.ambient.rgb * (0.78 + 0.22 * lean) * open * (finish.color + finish.shine * 0.6);

    // Just off the surface, so that it throws no shadow on itself.
    let lifted = settled(p + side * (0.004 / r + 2e-5 * sine));
    for (var i = 0u; i < u32(space.sight.z); i++) {
        let lamp = space.lamps[i];
        var way = toward(p, lamp.at);
        let reach = long(way);
        way = way / max(reach, 1e-6);
        if (measure(n, way) <= 0.0 || measure(side, way) <= 0.0) { continue; }
        var strong = 1.0;
        if (lamp.shape.x < 1.5) {
            var apart = reach;
            if (k < 0.0) { apart = asinh(reach); }
            if (k > 0.0) { apart = atan2(reach, measure(p, lamp.at)); }
            apart *= r;
            if (apart > lamp.color.w) { continue; }
            // Light spreads over as much as a ball of that size has round it.
            let wide = max(reach * r, max(lamp.shape.w, 0.05));
            let edge = apart / lamp.color.w;
            let fade = max(1.0 - edge * edge * edge * edge, 0.0);
            strong = fade * fade / (wide * wide);
            if (lamp.shape.x > 0.5) {
                let out = toward(lamp.at, p);
                let cosine = measure(out, lamp.aim) / max(long(out), 1e-6);
                let inside = clamp((cosine - lamp.shape.y) * lamp.shape.z, 0.0, 1.0);
                strong *= inside * inside;
            }
        }
        let more = lit(finish, n, v, way) * lamp.color.rgb * strong;
        // Too little to tell, and its shadows are the dear part.
        if (max(more.r, max(more.g, more.b)) * view.exposure < 0.0008) { continue; }
        light += more * open_to(lamp, between[in.tag][i], lifted);
    }
    light += surface.emissive.rgb * mix(vec3<f32>(1.0), glow, surface.maps.w);

    let clear = exp(-far * space.sight.y) * (1.0 - smoothstep(0.85, 1.0, far / space.sight.x));
    var out: FragmentOutput;
    out.color = vec4<f32>(mix(space.background.rgb, light * view.exposure, clear), 1.0);
    @if(TONEMAP_IN_SHADER) {
        out.color = tone_mapping(out.color, view.color_grading);
    }
    return out;
}
