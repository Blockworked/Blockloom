// The air and the clouds of every planet in sight, over the finished
// picture, and the stars and the sun where nothing stands in front. One
// pass from the ground to space: a ray goes through whatever shells lie on
// its way, in order, and there is no other sky to change over to.

import blockloom::planet::{
    PlanetBody, Stretch, then, in_ball, sun_at, sky_at, clear_air, cloud_at, phases, turned, PI,
};
import blockloom::hash::{hash_cell3, hash21};

// `air::AirView`, field for field.
struct AirView {
    // To the world's axes, counted from the eye.
    eye_from_clip: mat4x4<f32>,
    // The camera, and what it multiplies light by.
    eye: vec4<f32>,
    // Pixels across and down, and one over them.
    size: vec4<f32>,
    // How many bodies, steps through air, steps through clouds, 1 with a
    // sky of its own.
    count: vec4<u32>,
    // The bodies, nearest first.
    order: vec4<u32>,
    // Towards the sun and the sine of half its width; its light over the
    // air and how bright the stars are.
    sun: vec4<f32>,
    light: vec4<f32>,
    bodies: array<PlanetBody, 4>,
}

@group(0) @binding(0) var<uniform> air: AirView;
@group(0) @binding(1) var screen: texture_2d<f32>;
@if(MULTISAMPLED)
@group(0) @binding(2) var depth: texture_depth_multisampled_2d;
@if(!MULTISAMPLED)
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var tables: texture_2d_array<f32>;
@group(0) @binding(4) var even: sampler;
@group(0) @binding(5) var noise: texture_3d<f32>;
@group(0) @binding(6) var wrap: sampler;

const FAR: f32 = 1.0e9;

// Evenly spread over each few pixels, so steps don't show as bands.
fn grain(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

// Stars, each in a cell of a grid round the sky and about a pixel wide.
fn stars(way: vec3<f32>, pixel: f32) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    for (var layer = 0; layer < 2; layer++) {
        let scale = select(90.0, 210.0, layer == 1);
        let p = way * scale;
        let cell = vec3<i32>(floor(p));
        let h = hash_cell3(cell + vec3<i32>(layer * 977));
        let keep = hash_cell3(cell + vec3<i32>(313, 71, layer * 53));
        if keep.x > 0.045 {
            continue;
        }
        let star = normalize(vec3<f32>(cell) + 0.15 + h * 0.7);
        let off = length(way - star) / max(pixel * 0.85, 0.0004);
        let bright = pow(keep.y, 7.0) * 9.0 + 0.10;
        let warm = mix(vec3<f32>(1.0, 0.78, 0.6), vec3<f32>(0.72, 0.84, 1.0), keep.z);
        sum += warm * bright * exp(-off * off);
    }
    return sum;
}

// A stretch through the clouds, with the air between them.
fn through_clouds(body: PlanetBody, eye: vec3<f32>, way: vec3<f32>, from_: f32, to: f32, jitter: f32, count: i32) -> Stretch {
    var all = Stretch(vec3<f32>(0.0), vec3<f32>(1.0));
    if to <= from_ {
        return all;
    }
    // A ray along the edge of the world goes a long way through them.
    let layer = body.clouds.y - body.clouds.x;
    let steps = i32(f32(count) * clamp((to - from_) / (layer * 3.0), 1.0, 3.0));
    let sun = body.sun.xyz;
    let along = dot(way, sun);
    // Mostly forward, a little back, and the rest every way.
    let fore = phases(body, along).y;
    let phase = mix(1.0 / (4.0 * PI), fore, 0.45) + 0.02;
    let thick = layer;
    let lose = body.cloud_color.a * 22.0 / thick;
    let long = (to - from_) / f32(steps);
    // Far off the noise is finer than a step.
    let level = clamp(log2(max(length(eye) - body.clouds.y, from_) / (body.clouds.w * 24.0)), 0.0, 4.0);
    for (var k = 0; k < steps; k++) {
        let at = eye + way * (from_ + (f32(k) + jitter) * long);
        let much = cloud_at(body, noise, wrap, at, level < 2.0, level);
        if much <= 0.002 {
            continue;
        }
        let r = length(at);
        let up = dot(at, sun) / r;
        let lit = sun_at(body, tables, even, r - body.middle.w, up);
        let sky = sky_at(body, tables, even, up) + body.light.w;
        // What lies between here and the sun, from two looks that way.
        let near = cloud_at(body, noise, wrap, at + sun * thick * 0.18, false, level);
        let over = cloud_at(body, noise, wrap, at + sun * thick * 0.5, false, level);
        let deep = (near * 0.30 + over * 0.45) * thick * lose;
        // Light that bounced in it gets further than light that didn't.
        let gets = exp(-deep) * 0.75 + exp(-deep * 0.22) * 0.25;
        let share = (r - body.clouds.x) / thick;
        let light = (lit * phase * 2.6 * gets + sky * mix(0.35, 0.9, share) / (2.0 * PI)) * body.cloud_color.rgb;
        let keep = exp(-much * lose * long);
        all = then(all, Stretch(light * (1.0 - keep) * 1.9, vec3<f32>(keep)));
        if all.through.r < 0.01 {
            break;
        }
    }
    return all;
}

// All one planet puts between the eye and `far`.
fn shells(body: PlanetBody, eye: vec3<f32>, way: vec3<f32>, far: f32, jitter: f32) -> Stretch {
    var all = Stretch(vec3<f32>(0.0), vec3<f32>(1.0));
    let steps = i32(air.count.y);
    let cloudy = body.cloud_color.a > 0.0;
    let has_air = body.air.z > 0.5;
    if !has_air && !cloudy {
        return all;
    }
    let top = max(select(0.0, body.air.x, has_air), select(0.0, body.clouds.y, cloudy));
    let shell = in_ball(eye, way, top);
    let a = max(shell.x, 0.0);
    // The solid ball stops a ray even where its ground isn't drawn yet.
    let ground = in_ball(eye, way, body.middle.w * 0.97);
    var b = min(shell.y, far);
    if ground.y > ground.x && ground.x > 0.0 {
        b = min(b, ground.x);
    }
    if shell.y <= shell.x || b <= a {
        return all;
    }
    var at = a;
    if cloudy {
        let outer = in_ball(eye, way, body.clouds.y);
        let inner = in_ball(eye, way, body.clouds.x);
        if outer.y > outer.x {
            // In from above, then out again on the far side.
            let inside = inner.y > inner.x;
            var c = clamp(outer.x, a, b);
            var d = clamp(select(outer.y, inner.x, inside), a, b);
            let cloud_steps = i32(air.count.z);
            if d > c {
                all = then(all, clear_air(body, tables, even, eye, way, at, c, max(steps / 2, 2), jitter));
                all = then(all, through_clouds(body, eye, way, c, d, jitter, cloud_steps));
                at = c;
            }
            if inside {
                let e = clamp(inner.y, a, b);
                let f = clamp(outer.y, a, b);
                if f > e {
                    all = then(all, clear_air(body, tables, even, eye, way, at, e, steps, jitter));
                    all = then(all, through_clouds(body, eye, way, e, f, jitter, cloud_steps));
                    at = e;
                }
            }
        }
    }
    // Long ways along the ground need more than short ones up.
    return then(all, clear_air(body, tables, even, eye, way, at, b, steps, jitter));
}

// Water between the eye and what it sees, for an eye under the sea.
fn under_water(body: PlanetBody, eye: vec3<f32>, way: vec3<f32>, far: f32) -> Stretch {
    if body.sea.x <= 0.0 || length(eye) >= body.sea.x {
        return Stretch(vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let end = min(in_ball(eye, way, body.sea.x).y, far);
    let clear = body.sea.y * 3.0;
    let keep = exp(-end / vec3<f32>(clear * 0.45, clear, clear * 1.2));
    let high = dot(normalize(eye), body.sun.xyz);
    let deep = body.sea.x - length(eye);
    let light = (sun_at(body, tables, even, 0.0, high) * saturate(high) + sky_at(body, tables, even, high))
        * exp(-deep / (clear * 2.0));
    return Stretch(mix(body.shallow.rgb, body.deep.rgb, 0.35) / PI * light * (1.0 - keep), keep);
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    let scene = textureLoad(screen, pixel, 0);
    let z = textureLoad(depth, pixel, 0);
    let uv = position.xy * air.size.zw;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let near = air.eye_from_clip * vec4<f32>(ndc, 1.0, 1.0);
    let mid = air.eye_from_clip * vec4<f32>(ndc, 0.5, 1.0);
    let way = normalize(mid.xyz / mid.w - near.xyz / near.w);
    let wide = length(fwidth(way));
    let eye = air.eye.xyz;
    let nothing = z <= 0.0;
    var far = FAR;
    if !nothing {
        let hit = air.eye_from_clip * vec4<f32>(ndc, z, 1.0);
        far = length(hit.xyz / hit.w);
    }
    let jitter = mix(0.3, 0.7, grain(position.xy));

    var all = Stretch(vec3<f32>(0.0), vec3<f32>(1.0));
    for (var k = 0u; k < air.count.x; k++) {
        let body = air.bodies[air.order[k]];
        let from_middle = eye - body.middle.xyz;
        let close = -dot(from_middle, way);
        let reach = length(from_middle + way * close);
        if reach > max(body.air.x, body.clouds.y) {
            continue;
        }
        all = then(all, under_water(body, from_middle, way, far));
        all = then(all, shells(body, from_middle, way, far, jitter));
    }
    var behind = scene.rgb;
    if nothing && air.count.w == 1u {
        var hidden = false;
        // A planet whose ground hasn't come yet is still in front of stars.
        for (var k = 0u; k < air.count.x; k++) {
            let body = air.bodies[air.order[k]];
            let ball = in_ball(eye - body.middle.xyz, way, body.middle.w * 0.97);
            hidden = hidden || (ball.y > ball.x && ball.y > 0.0 && ball.x > 0.0);
        }
        if !hidden {
            let off = length(way - air.sun.xyz);
            let disk = 1.0 - smoothstep(air.sun.w - wide, air.sun.w + wide, off);
            let glow = exp(-off / (air.sun.w * 2.2)) * 0.0022;
            let solid = PI * air.sun.w * air.sun.w;
            behind += air.light.rgb / solid * (disk + glow) * air.eye.w;
            // The picture keeps one exposure, so the day has to put the stars
            // out the way an eye that got used to it would.
            let day = dot(all.light, vec3<f32>(0.33)) * 1500.0;
            behind += stars(way, wide) * air.light.a * air.eye.w / (1.0 + day * day);
        }
    }
    let strength = air.light.rgb * air.eye.w;
    let color = behind * all.through + all.light * strength;
    return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(60000.0)), scene.a);
}
