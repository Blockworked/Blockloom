// A round body with things that glow on it: its own surface, the marks they
// leave and what they give off. Each pixel near a glow is worked out on the
// true sphere at many points, so one thinner than a pixel keeps its light and
// one behind the limb is cut there. The ball stands out by a pixel and a half
// where something glows, or pixels that hold a sliver of it would be half drawn.

import bevy_pbr::decal::clustered::apply_decals;
import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, FragmentOutput, decompress_vertex},
    mesh_functions,
    mesh_view_bindings::view,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    view_transformations::position_world_to_clip,
};
import bevy_pbr::render::utils::coords_to_viewport_uv;
import blockloom::noise::value2;

// `GlowUniform` and `GlowsUniform` in luminous.rs, field for field.
struct Glow {
    // Nits per channel, and how much dimmer the edge is.
    given: vec4<f32>,
    // Towards its middle in the body's frame, and the radians that hold it.
    middle: vec4<f32>,
    // The mark's kind, how deep, how stained, and the thinnest half width.
    mark: vec4<f32>,
    tint: vec4<f32>,
}

struct Glows {
    // The body's middle and radius.
    body: vec4<f32>,
    // Rows from the world to the body's frame, and how many events there are.
    x: vec4<f32>,
    y: vec4<f32>,
    z: vec4<f32>,
    glows: array<Glow, 8>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> held: Glows;
// Radians past the edge and the half width there, the body unrolled.
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var regions: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var regions_sampler: sampler;

// Points across a pixel, more the thinner a glow is drawn.
const FEWEST: f32 = 4.0;
const MOST: f32 = 64.0;
const PI: f32 = 3.14159265;

fn count() -> i32 {
    return i32(held.x.w);
}

// Out of the world into the body's frame, and back.
fn inward(way: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(held.x.xyz, way), dot(held.y.xyz, way), dot(held.z.xyz, way));
}

fn outward(way: vec3<f32>) -> vec3<f32> {
    return held.x.xyz * way.x + held.y.xyz * way.y + held.z.xyz * way.z;
}

fn is_hot(i: i32) -> bool {
    return dot(held.glows[i].given.rgb, vec3<f32>(1.0)) > 0.0 && held.glows[i].middle.w > 0.0;
}

// Radians a direction in the body's frame lies past what holds the glow.
fn past(i: i32, normal: vec3<f32>) -> f32 {
    let middle = held.glows[i].middle;
    return atan2(length(cross(normal, middle.xyz)), dot(normal, middle.xyz)) - middle.w;
}

// Radians past the edge, and the half width there: `Region::near` in core.
fn near(i: i32, normal: vec3<f32>) -> vec2<f32> {
    let uv = vec2<f32>(
        0.5 + atan2(-normal.x, -normal.z) / (2.0 * PI),
        0.5 - asin(clamp(normal.y, -1.0, 1.0)) / PI,
    );
    return textureSampleLevel(regions, regions_sampler, uv, i, 0.0).xy;
}

// The share of the full glow given off there: `Region::glow` in core.
fn glow_at(i: i32, normal: vec3<f32>) -> f32 {
    let found = near(i, normal);
    if found.x > 0.0 {
        return 0.0;
    }
    let x = max(1.0 + found.x / found.y, 0.0);
    return 1.0 - held.glows[i].given.w * x * x;
}

fn ray_at(position: vec2<f32>) -> vec3<f32> {
    let uv = coords_to_viewport_uv(position, view.main_pass_viewport);
    let clip = view.view_from_clip * vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 1.0, 1.0);
    return normalize((view.world_from_view * vec4<f32>(clip.xyz / clip.w, 0.0)).xyz);
}

// Metres a pixel spans at a point.
fn pixel_at(place: vec3<f32>) -> f32 {
    let deep = length(place - view.world_position.xyz);
    return 2.0 * deep / (view.clip_from_view[1][1] * view.main_pass_viewport.w);
}

// The part of a pixel that one glow can show in, as its least corner and size
// in pixels from the pixel's middle. Points are laid in there alone, so a body
// of few pixels gets as many of them as a near one.
fn window_of(i: i32, position: vec2<f32>) -> vec4<f32> {
    let whole = vec4<f32>(-0.5, -0.5, 1.0, 1.0);
    let held_in = held.glows[i].middle;
    let wide = held_in.w > PI / 2.0;
    let middle = held.body.xyz + select(outward(held_in.xyz) * cos(held_in.w), vec3<f32>(0.0), wide) * held.body.w;
    let radius = held.body.w * select(sin(held_in.w), 1.0, wide);
    let to = middle - view.world_position.xyz;
    let clip = view.clip_from_world * vec4<f32>(middle, 1.0);
    if clip.w <= radius * 2.0 {
        return whole;
    }
    let at = (clip.xy / clip.w * vec2<f32>(0.5, -0.5) + 0.5) * view.main_pass_viewport.zw + view.main_pass_viewport.xy;
    // A ball is drawn longer towards the edges of a wide view.
    let slant = dot(to, to) / (clip.w * clip.w);
    let reach = radius / pixel_at(middle) * slant * 1.15 + 0.01;
    let low = clamp(at - position - reach, vec2<f32>(-0.5), vec2<f32>(0.5));
    let high = clamp(at - position + reach, vec2<f32>(-0.5), vec2<f32>(0.5));
    return vec4<f32>(low, high - low);
}

// What a whole pixel sees of one glow, in nits. `across` is how many pixels
// wide the thinnest of it is drawn.
fn given_in(position: vec2<f32>, i: i32, across: f32) -> vec3<f32> {
    let window = window_of(i, position);
    if window.z * window.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let side = i32(clamp(ceil(3.0 * max(window.z, window.w) / max(across, 1e-3)), FEWEST, MOST));
    let middle = held.body.xyz - view.world_position.xyz;
    let radius = held.body.w;
    var sum = 0.0;
    for (var k = 0; k < side * side; k++) {
        // Spread evenly with no rows, which a limb along them would fall between.
        let step = window.xy + window.zw * fract(vec2<f32>(0.7548777, 0.5698403) * f32(k) + 0.5);
        let ray = ray_at(position + step);
        let along = dot(middle, ray);
        let aside = middle - ray * along;
        let gap = radius * radius - dot(aside, aside);
        if gap > 0.0 {
            sum += glow_at(i, inward(-(aside + ray * sqrt(gap)) / radius));
        }
    }
    return held.glows[i].given.rgb * sum / f32(side * side) * window.z * window.w;
}

// How steeply the ground climbs away from a crater's middle, `x` half widths
// out.
fn crater(x: f32) -> f32 {
    let peak = -3.5 * (x / 0.16) * exp(-(x * x) / 0.0256);
    let wall = 2.4 * exp(-pow((x - 0.82) / 0.13, 2.0));
    let apron = -1.5 * smoothstep(0.96, 1.08, x) * exp(-max(x - 1.0, 0.0) / 0.22);
    return peak + wall + apron;
}

// The same for a trench: steep walls, and a lip thrown up beside them.
fn crack(x: f32) -> f32 {
    let wall = 2.6 * smoothstep(0.1, 0.45, x) * (1.0 - smoothstep(0.85, 1.05, x));
    let lip = -1.1 * smoothstep(1.0, 1.15, x) * exp(-max(x - 1.1, 0.0) / 0.35);
    return wall + lip;
}

@vertex
fn vertex(packed: Vertex) -> VertexOutput {
    let vertex = decompress_vertex(packed, packed.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(packed.instance_index);
    var out: VertexOutput;
    out.world_normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, packed.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    let normal = normalize(out.world_position.xyz - held.body.xyz);
    let pixel = pixel_at(out.world_position.xyz);
    for (var i = 0; i < count(); i++) {
        if is_hot(i) && past(i, inward(normal)) < 0.05 + 3.0 * pixel / held.body.w {
            out.world_position += vec4<f32>(normal * pixel * 1.5, 0.0);
            break;
        }
    }
    out.position = position_world_to_clip(out.world_position.xyz);
@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(world_from_local, vertex.tangent, packed.instance_index);
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = packed.instance_index;
@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(packed.instance_index, world_from_local[3]);
    return out;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    // Where the middle of the pixel meets the true ball, or the limb beside it:
    // the mesh is a little off it, and by a lot of its turn near the limb.
    let middle = held.body.xyz - view.world_position.xyz;
    let ray = ray_at(in.position.xy);
    let aside = middle - ray * dot(middle, ray);
    let bulge = 1.0 - dot(aside, aside) / (held.body.w * held.body.w);
    let facing = sqrt(max(bulge, 0.0));
    let body = inward(normalize(-aside / held.body.w - ray * facing));
    // Radians of the body one pixel spans, where it is seen face on and here.
    let square = pixel_at(in.world_position.xyz) / held.body.w;
    let pixel = square / max(facing, sqrt(square));

    for (var i = 0; i < count(); i++) {
        let mark = held.glows[i].mark;
        let reach = mark.w * 2.5;
        if mark.x < 0.5 || max(mark.y, mark.z) <= 0.0 || past(i, body) > reach {
            continue;
        }
        let here = near(i, body);
        let x = max(1.0 + here.x / here.y, 0.0);
        if x > 3.0 {
            continue;
        }
        // A mark finer than the pixels would only sparkle.
        let clear = saturate(1.0 - pixel / here.y);
        let stain = mark.z * clear * (1.0 - smoothstep(0.85, 1.1, x));
        var color = mix(pbr.material.base_color.rgb, held.glows[i].tint.rgb, stain);
        if mark.x < 2.5 {
            // Away from the middle, by how the distance to the edge grows.
            let side = normalize(cross(body, select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(body.y) > 0.9)));
            let up = cross(body, side);
            let step = max(here.y * 0.06, 0.004);
            let slope = vec2<f32>(
                near(i, normalize(body + side * step)).x - near(i, normalize(body - side * step)).x,
                near(i, normalize(body + up * step)).x - near(i, normalize(body - up * step)).x,
            ) / (2.0 * step);
            let away = outward(side * slope.x + up * slope.y) / max(length(slope), 1.0);
            let depth = mark.y * clear;
            if mark.x < 1.5 {
                let middle = held.glows[i].middle.xyz;
                let east = normalize(cross(select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(middle.x) > 0.9), middle));
                let round = normalize(vec2<f32>(dot(body, east), dot(body, cross(middle, east))) + 1e-6);
                // An uneven rim and streaks thrown out past it.
                let ragged = value2(round * 3.1 + 7.0) - 0.5;
                let streak = value2(round * 9.0 + 31.0);
                let thrown = smoothstep(0.95, 1.1, x) * (1.0 - smoothstep(1.1, 3.0, x)) * smoothstep(0.35, 0.8, streak);
                let floor = 1.0 - smoothstep(0.5, 0.95, x);
                pbr.N = normalize(pbr.N - away * crater(x * (1.0 + 0.16 * ragged)) * depth * 0.42);
                color *= 1.0 + depth * (0.9 * thrown - 0.45 * floor);
            } else {
                pbr.N = normalize(pbr.N - away * crack(x) * depth * 0.5);
                color *= 1.0 - depth * 0.55 * (1.0 - smoothstep(0.55, 1.0, x));
            }
        }
        pbr.material.base_color = vec4<f32>(color, pbr.material.base_color.a);
    }

    var hot = 0u;
    var clean = true;
    for (var i = 0; i < count(); i++) {
        if is_hot(i) && past(i, body) < 0.05 + pixel * 6.0 {
            hot |= 1u << u32(i);
            // Nothing in this pixel but the inside, or nothing of it at all.
            clean = clean && abs(near(i, body).x) > pixel * 2.0;
        }
    }

    apply_decals(&pbr);
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, apply_pbr_lighting(pbr));
    if hot != 0u {
        // Near the limb, or all over a body of few pixels, a glow can be as
        // thin as it bulges.
        let limb = facing < max(0.15, sqrt(2.0 * square)) || square > 0.05;
        var given = vec3<f32>(0.0);
        for (var i = 0; i < count(); i++) {
            if (hot & (1u << u32(i))) == 0u {
                continue;
            }
            if clean && !limb {
                given += held.glows[i].given.rgb * glow_at(i, body);
            } else {
                let thin = held.glows[i].mark.w;
                let across = select(thin * facing / 3.0, 1.0 - cos(thin), limb) / square;
                given += given_in(in.position.xy, i, across);
            }
        }
        if bulge <= 0.0 {
            // Past the limb there is only what the pixel's rim gives off.
            if dot(given, vec3<f32>(1.0)) <= 0.0 {
                discard;
            }
            out.color = vec4<f32>(0.0, 0.0, 0.0, out.color.a);
        }
        out.color = vec4<f32>(out.color.rgb + min(given * view.exposure, vec3<f32>(60000.0)), out.color.a);
    }
    return out;
}
