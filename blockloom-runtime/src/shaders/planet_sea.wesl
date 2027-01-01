// A planet's sea, one height all the way round. How much of the bed shows
// depends on how far a ray goes through the water, its waves are in the
// normal, and far out, where they are finer than a pixel, they make the
// sun's glint wide instead.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_types::{pbr_input_new, STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED},
    pbr_functions::main_pass_post_lighting_processing,
    view_transformations::{position_ndc_to_world, uv_to_ndc, frag_coord_to_uv},
    mesh_view_types,
    shadows,
    mesh_view_bindings as view_bindings,
};
import blockloom::planet::{PlanetBody, Stretch, sun_at, sky_at, to_star, lit_share, cloud_shade, clear_air, in_ball, turned, CELLS, PI};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> which: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage, read> bodies: array<PlanetBody>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var tables: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var even: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var noise: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var wrap: sampler;

// What lies behind the water, as the depth pass left it. None without one.
@if(DEPTH_PREPASS)
fn depth_behind(pixel: vec2<f32>) -> f32 {
    return textureLoad(view_bindings::depth_prepass_texture, vec2<i32>(i32(pixel.x), i32(pixel.y)), 0);
}
@else
fn depth_behind(pixel: vec2<f32>) -> f32 {
    return -1.0;
}

fn sun_shadow(world: vec4<f32>, normal: vec3<f32>, to_sun: vec3<f32>, pixel: vec2<f32>) -> f32 {
    let view = &view_bindings::view;
    let view_z = dot(vec4<f32>(
        (*view).view_from_world[0].z,
        (*view).view_from_world[1].z,
        (*view).view_from_world[2].z,
        (*view).view_from_world[3].z,
    ), world);
    for (var i = 0u; i < view_bindings::lights.n_directional_lights; i++) {
        let light = &view_bindings::lights.directional_lights[i];
        if ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u
            && dot((*light).direction_to_light, to_sun) > 0.9999 {
            return shadows::fetch_directional_shadow(i, world, normal, view_z, pixel);
        }
    }
    return 1.0;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    let body = bodies[u32(which.x + 0.5)];
    let world = in.world_position;
    let from_middle = world.xyz - body.middle.xyz;
    let up = normalize(from_middle);
    let p = turned(body.turn, from_middle);
    var column = 10.0;
    @if(VERTEX_UVS_A) {
        column = in.uv.x;
    }
    if column < -0.4 {
        discard;
    }
    column = max(column, 0.0);
    let eye = view_bindings::view.world_position.xyz;
    let far = distance(eye, world.xyz);
    let to_eye = (eye - world.xyz) / max(far, 1e-3);
    let seconds = body.air.w;

    // Waves of three sizes, each going its own way. Averaged away once they
    // are under a pixel, which `rough` makes up for.
    let long = body.sea.w;
    let w1 = textureSample(noise, wrap, p / (long * 0.7 * CELLS) + vec3<f32>(0.011, 0.007, -0.009) * seconds * 1.4);
    let w2 = textureSample(noise, wrap, p / (long * 0.21 * CELLS) + vec3<f32>(-0.017, 0.013, 0.008) * seconds * 1.9);
    let w3 = textureSample(noise, wrap, p / (long * 0.043 * CELLS) + vec3<f32>(0.03, -0.021, 0.027) * seconds * 2.3);
    let steep = saturate(body.sea.z / long * 18.0);
    let calm = smoothstep(0.0, 2.5, column);
    let g = ((w1.rgb - 0.5) * 1.2 + (w2.rgb - 0.5) * 1.0 + (w3.rgb - 0.5) * 0.8) * steep * mix(0.5, 1.0, calm);
    let lean = turned(vec4<f32>(-body.turn.xyz, body.turn.w), g);
    let flat_normal = select(-up, up, dot(up, to_eye) > 0.0);
    var normal = normalize(flat_normal - (lean - up * dot(lean, up)));
    if dot(normal, to_eye) < 0.02 {
        normal = normalize(normal + to_eye * (0.02 - dot(normal, to_eye)));
    }
    let footprint = length(fwidth(p));
    let blur = smoothstep(0.1, 6.0, footprint / long * 8.0);
    let rough = mix(0.12, 0.38, blur) * mix(0.6, 1.0, steep);

    let to_sun = to_star(body, from_middle);
    let high = dot(up, to_sun);
    let r = length(from_middle);
    let starlight = body.light.rgb * lit_share(body, from_middle);
    let sunlight = starlight * sun_at(body, tables, even, r - body.middle.w, high);
    let sky = starlight * sky_at(body, tables, even, high) + body.light.rgb * body.light.w;
    let shade = sun_shadow(world, up, to_sun, in.position.xy) * cloud_shade(body, noise, wrap, from_middle);

    // How far the ray goes through water before it meets something.
    var through = column / max(abs(dot(to_eye, up)), 0.12);
    let behind = depth_behind(in.position.xy);
    if behind > 0.0 {
        let ndc = vec3<f32>(uv_to_ndc(frag_coord_to_uv(in.position.xy)), behind);
        through = min(distance(position_ndc_to_world(ndc), eye) - far, through * 4.0 + 1.0);
    }
    through = max(through, 0.0);
    let clear = body.sea.y;
    let hides = 1.0 - exp(-through / clear);
    // What the water itself gives back of the light in it.
    let tint = mix(body.shallow.rgb, body.deep.rgb, 1.0 - exp(-column / (clear * 2.5)));
    let inside = tint / PI * (sunlight * saturate(high) * shade + sky) ;

    let nv = max(dot(normal, to_eye), 0.02);
    let mirror = 0.02 + 0.98 * pow(1.0 - nv, 5.0) / (1.0 + 2.0 * rough);
    // The sky it mirrors, up to where the air ends.
    var back = reflect(-to_eye, normal);
    let sinks = dot(back, up);
    if sinks < 0.03 {
        back = normalize(back + up * (0.03 - sinks));
    }
    var mirrored = sky / PI * 0.6;
    if body.air.z > 0.5 {
        let end = in_ball(from_middle, back, body.air.x).y;
        mirrored = body.light.rgb * clear_air(body, tables, even, from_middle, back, 0.0, end, 5, 0.4).light;
    }
    // The sun's glint.
    let h = normalize(to_sun + to_eye);
    let nh = saturate(dot(normal, h));
    let nl = saturate(dot(normal, to_sun));
    let al = max(rough * rough, 0.002);
    let d = al * al / (PI * pow(nh * nh * (al * al - 1.0) + 1.0, 2.0));
    let f = 0.02 + 0.98 * pow(1.0 - saturate(dot(h, to_eye)), 5.0);
    let v = 0.25 / max(mix(nl * nv, 1.0, al * 0.5), 0.02);
    let glint = sunlight * shade * nl * min(d * v, 400.0) * f;

    // Foam where it is shallow, and on the steepest crests.
    let lace = w2.a * 0.6 + w3.a * 0.55;
    let pulse = 0.5 + 0.5 * sin(seconds * 0.9 + w1.a * 11.0);
    let shore = (1.0 - smoothstep(0.05, 0.5 + 0.9 * pulse, column)) * smoothstep(0.42, 0.62, lace + 0.12);
    let crest = smoothstep(0.66, 0.80, w1.a * 0.6 + w2.a * 0.5) * steep * (1.0 - blur) * 0.5;
    let foam = saturate((shore + crest) * body.deep.a);
    let froth = 0.75 / PI * (sunlight * saturate(high) * shade + sky);

    var color = inside * hides * (1.0 - mirror) + mirrored * mirror + glint;
    var alpha = 1.0 - (1.0 - hides) * (1.0 - mirror);
    color = mix(color, froth, foam);
    alpha = mix(alpha, 1.0, foam);
    // The very edge thins out.
    let edge = smoothstep(0.0, 0.12, column);
    color *= edge;
    alpha *= edge;
    if !front {
        // From below: what light comes through it.
        color = inside * 0.5 + sky / PI * 0.25 * pow(nv, 2.0);
        alpha = 0.75;
    }
    color *= view_bindings::view.exposure;
    var pbr = pbr_input_new();
    pbr.material.flags = STANDARD_MATERIAL_FLAGS_ALPHA_MODE_PREMULTIPLIED;
    pbr.frag_coord = in.position;
    pbr.world_position = world;
    pbr.world_normal = up;
    pbr.N = normal;
    pbr.V = to_eye;
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, vec4<f32>(min(color, vec3<f32>(60000.0)), alpha));
    return out;
}
