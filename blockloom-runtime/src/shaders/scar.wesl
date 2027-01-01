// A round body with an impact scar: its own surface, a crater once it has
// hit, and what the scar gives off. Each pixel near the scar is worked out on
// the true sphere at many points, so a scar thinner than a pixel keeps its
// light and one behind the limb is cut there. The ball stands out by a pixel
// where the scar is, or a sliver at the limb would fall between two of them.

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

// `ScarUniform` in scar.rs, field for field.
struct Scar {
    // The body's middle and radius.
    body: vec4<f32>,
    // Towards the scar's middle, and its reach in radians.
    towards: vec4<f32>,
    // Nits per channel, and how much dimmer the edge is.
    glow: vec4<f32>,
    // How deep the crater looks, 0 before it hits.
    crater: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> scar: Scar;

// Points across a pixel, more the thinner the scar is drawn.
const FEWEST: f32 = 4.0;
const MOST: f32 = 32.0;

// Radians from the scar's middle.
fn off_middle(normal: vec3<f32>) -> f32 {
    return atan2(length(cross(normal, scar.towards.xyz)), dot(normal, scar.towards.xyz));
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

// The share of the scar's full glow a whole pixel sees. `Cap::glow` in core is
// the same curve.
fn glow_in(position: vec2<f32>) -> f32 {
    let middle = scar.body.xyz - view.world_position.xyz;
    let radius = scar.body.w;
    // How many pixels the cap bulges: as thin as it gets at the limb.
    let bulge = radius * (1.0 - cos(scar.towards.w)) / pixel_at(scar.body.xyz);
    let side = i32(clamp(ceil(2.0 / max(bulge, 1e-3)), FEWEST, MOST));
    var sum = 0.0;
    for (var i = 0; i < side * side; i++) {
        let step = (vec2<f32>(f32(i % side), f32(i / side)) + 0.5) / f32(side) - 0.5;
        let ray = ray_at(position + step);
        let along = dot(middle, ray);
        let aside = middle - ray * along;
        let gap = radius * radius - dot(aside, aside);
        if gap <= 0.0 {
            continue;
        }
        let normal = -(aside + ray * sqrt(gap)) / radius;
        let x = off_middle(normal) / scar.towards.w;
        if x <= 1.0 {
            sum += 1.0 - scar.glow.w * x * x;
        }
    }
    return sum / f32(side * side);
}

// How steeply the ground climbs away from the crater's middle, `x` reaches out.
fn climb(x: f32) -> f32 {
    let peak = -3.5 * (x / 0.16) * exp(-(x * x) / 0.0256);
    let wall = 2.4 * exp(-pow((x - 0.82) / 0.13, 2.0));
    let apron = -1.5 * smoothstep(0.96, 1.08, x) * exp(-max(x - 1.0, 0.0) / 0.22);
    return peak + wall + apron;
}

@vertex
fn vertex(packed: Vertex) -> VertexOutput {
    let vertex = decompress_vertex(packed, packed.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(packed.instance_index);
    var out: VertexOutput;
    out.world_normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, packed.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    let normal = normalize(out.world_position.xyz - scar.body.xyz);
    let pixel = pixel_at(out.world_position.xyz);
    if dot(scar.glow.rgb, vec3<f32>(1.0)) > 0.0
        && off_middle(normal) < scar.towards.w + 0.05 + 3.0 * pixel / scar.body.w {
        out.world_position += vec4<f32>(normal * pixel, 0.0);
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

// Whether the middle of a pixel is on the true ball.
fn on_ball(position: vec2<f32>) -> bool {
    let middle = scar.body.xyz - view.world_position.xyz;
    let aside = middle - ray_at(position) * dot(middle, ray_at(position));
    return dot(aside, aside) < scar.body.w * scar.body.w;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let normal = normalize(in.world_position.xyz - scar.body.xyz);
    let reach = scar.towards.w;
    let angle = off_middle(normal);
    // Radians of the body one pixel spans.
    let pixel = length(fwidth(in.world_position.xyz)) / scar.body.w;

    let x = angle / reach;
    if scar.crater.x > 0.0 && x < 3.0 {
        let out = normal * dot(normal, scar.towards.xyz) - scar.towards.xyz;
        let long = length(out);
        if long > 1e-5 {
            let away = out / long;
            let side = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(scar.towards.x) > 0.9);
            let east = normalize(cross(side, scar.towards.xyz));
            let round = atan2(dot(away, cross(scar.towards.xyz, east)), dot(away, east));
            // An uneven rim and streaks thrown out past it.
            let ragged = value2(vec2<f32>(cos(round), sin(round)) * 3.1 + 7.0) - 0.5;
            let clear = saturate(1.0 - pixel / reach);
            let depth = scar.crater.x * clear;
            pbr.N = normalize(pbr.N - away * climb(x * (1.0 + 0.16 * ragged)) * depth * 0.42);
            let streak = value2(vec2<f32>(cos(round), sin(round)) * 9.0 + 31.0);
            let thrown = smoothstep(0.95, 1.1, x) * (1.0 - smoothstep(1.1, 3.0, x)) * smoothstep(0.35, 0.8, streak);
            let floor = 1.0 - smoothstep(0.5, 0.95, x);
            let shade = 1.0 + depth * (0.9 * thrown - 0.45 * floor);
            pbr.material.base_color = vec4<f32>(pbr.material.base_color.rgb * shade, pbr.material.base_color.a);
        }
    }

    apply_decals(&pbr);
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, apply_pbr_lighting(pbr));
    if dot(scar.glow.rgb, vec3<f32>(1.0)) > 0.0 && angle < reach + 0.05 + pixel * 6.0 {
        let share = glow_in(in.position.xy);
        if !on_ball(in.position.xy) {
            // Past the limb there is only what the pixel's rim gives off.
            if share <= 0.0 {
                discard;
            }
            out.color = vec4<f32>(0.0, 0.0, 0.0, out.color.a);
        }
        let given = scar.glow.rgb * share * view.exposure;
        out.color = vec4<f32>(out.color.rgb + min(given, vec3<f32>(60000.0)), out.color.a);
    }
    return out;
}
