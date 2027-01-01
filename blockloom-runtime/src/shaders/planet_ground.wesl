// A planet's ground. Its color and its shape come with the corners; this
// breaks them up close by, and lights each place by its own sun: how high
// the sun stands there, what the air has left of it, and that place's sky.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_types::pbr_input_new,
    pbr_functions::main_pass_post_lighting_processing,
    pbr_lighting as lighting,
    pbr_lighting::LAYER_BASE,
    clustered_forward as clustering,
    mesh_view_types,
    shadows,
    mesh_view_bindings as view_bindings,
};
import blockloom::planet::{PlanetBody, sun_at, sky_at, to_star, lit_share, cloud_shade, turned, CELLS, PI};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> which: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage, read> bodies: array<PlanetBody>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var tables: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var even: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var noise: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var wrap: sampler;

// The share of the sun that falls on a place, past everything the shadow
// maps hold.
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

// The lamps of the scene, as on anything else.
fn lamps(world: vec4<f32>, normal: vec3<f32>, flat_normal: vec3<f32>, to_eye: vec3<f32>, color: vec3<f32>, rough: f32, pixel: vec2<f32>) -> vec3<f32> {
    var input: lighting::LightingInput;
    input.layers[LAYER_BASE].NdotV = max(dot(normal, to_eye), 0.0001);
    input.layers[LAYER_BASE].N = normal;
    input.layers[LAYER_BASE].R = reflect(-to_eye, normal);
    input.layers[LAYER_BASE].perceptual_roughness = rough;
    input.layers[LAYER_BASE].roughness = lighting::perceptualRoughnessToRoughness(rough);
    input.P = world.xyz;
    input.V = to_eye;
    input.diffuse_color = color;
    input.metallic = 0.0;
    input.F0_dielectric = vec3<f32>(0.03);
    input.F0_metallic = color;
    input.F_ab = lighting::F_AB(rough, input.layers[LAYER_BASE].NdotV);
    let view = &view_bindings::view;
    let view_z = dot(vec4<f32>(
        (*view).view_from_world[0].z,
        (*view).view_from_world[1].z,
        (*view).view_from_world[2].z,
        (*view).view_from_world[3].z,
    ), world);
    let cluster = clustering::view_fragment_cluster_index(pixel, view_z, (*view).clip_from_view[3].w == 1.0);
    let ranges = clustering::unpack_clusterable_object_index_ranges(cluster);
    var sum = vec3<f32>(0.0);
    for (var i = ranges.first_point_light_index_offset; i < ranges.first_spot_light_index_offset; i++) {
        let id = clustering::get_clusterable_object_id(i);
        var shadow = 1.0;
        if (view_bindings::clustered_lights.data[id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = shadows::fetch_point_shadow(id, world, flat_normal, pixel);
        }
        sum += lighting::point_light(id, &input, true, true) * shadow;
    }
    for (var i = ranges.first_spot_light_index_offset; i < ranges.first_rect_light_index_offset; i++) {
        let id = clustering::get_clusterable_object_id(i);
        var shadow = 1.0;
        if (view_bindings::clustered_lights.data[id].flags & mesh_view_types::POINT_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            shadow = shadows::fetch_spot_shadow(id, world, flat_normal, view_bindings::clustered_lights.data[id].shadow_map_near_z, pixel);
        }
        sum += lighting::spot_light(id, &input, true) * shadow;
    }
    return sum;
}

// Colors for the tiles' levels, coarse to fine.
fn level_color(level: f32) -> vec3<f32> {
    let t = level * 0.9;
    return 0.5 + 0.5 * cos(vec3<f32>(0.0, 2.1, 4.2) + t * 2.4);
}

@fragment
fn fragment(in: VertexOutput) -> FragmentOutput {
    let body = bodies[u32(which.x + 0.5)];
    let world = in.world_position;
    let from_middle = world.xyz - body.middle.xyz;
    let r = length(from_middle);
    let up = from_middle / r;
    var flat_normal = normalize(in.world_normal);
    // In the planet's own axes, so nothing swims when it turns.
    let p = turned(body.turn, from_middle);
    var corner = vec4<f32>(0.2, 0.3, 0.1, 0.5);
    @if(VERTEX_COLORS) {
        corner = in.color;
    }
    var more = vec2<f32>(0.0);
    @if(VERTEX_UVS_A) {
        more = in.uv;
    }
    let rock = corner.a;
    let plants = more.x;
    let height = more.y;

    // Each size of bump fades out by itself once it is under a pixel.
    let small = textureSample(noise, wrap, p / (0.45 * CELLS));
    let middle = textureSample(noise, wrap, p / (3.1 * CELLS));
    let large = textureSample(noise, wrap, p / (23.0 * CELLS));
    let huge = textureSample(noise, wrap, p / (170.0 * CELLS));
    // Rock lies in bands.
    let bands = textureSample(noise, wrap, vec3<f32>((height + large.a * 9.0) / (5.5 * CELLS), 0.37, huge.a * 0.4)).a;

    var color = corner.rgb;
    let speckle = (small.a - 0.5) * mix(0.55, 0.9, plants) + (middle.a - 0.5) * 0.7 + (large.a - 0.5) * 0.5 + (huge.a - 0.5) * 0.35;
    color *= max(1.0 + speckle, 0.25);
    color = mix(color, color * mix(vec3<f32>(0.72, 0.68, 0.66), vec3<f32>(1.28, 1.22, 1.12), bands), rock);
    // Dry and green patches in what grows.
    color *= mix(vec3<f32>(1.0), mix(vec3<f32>(1.25, 1.02, 0.72), vec3<f32>(0.78, 1.0, 0.82), saturate(large.a * 1.6 - 0.3)), plants * 0.7);

    let bump = (small.rgb - 0.5) * mix(0.35, 0.75, rock)
        + (middle.rgb - 0.5) * mix(0.4, 1.1, rock)
        + (large.rgb - 0.5) * mix(0.2, 0.7, rock);
    let lean = turned(vec4<f32>(-body.turn.xyz, body.turn.w), bump);
    var normal = normalize(flat_normal - (lean - flat_normal * dot(lean, flat_normal)) * 0.55);
    var rough = mix(0.95, 0.82, rock);
    // Wet where waves reach.
    if body.sea.x > 0.0 {
        let over = r - body.sea.x + (middle.a - 0.5) * 0.8;
        let wet = 1.0 - smoothstep(0.1, 1.1, over);
        color *= mix(1.0, 0.55, wet);
        rough = mix(rough, 0.35, wet * (1.0 - plants));
    }

    let eye = view_bindings::view.world_position.xyz;
    let to_eye = normalize(eye - world.xyz);
    let pixel = in.position.xy;
    let to_sun = to_star(body, from_middle);
    let high = dot(up, to_sun);
    let starlight = body.light.rgb * lit_share(body, from_middle);
    let sunlight = starlight * sun_at(body, tables, even, r - body.middle.w, high);
    let sky = starlight * sky_at(body, tables, even, high) + body.light.rgb * body.light.w;

    let facing = saturate(dot(normal, to_sun));
    var direct = vec3<f32>(0.0);
    if facing > 0.0 && max(sunlight.r, max(sunlight.g, sunlight.b)) > 0.0 {
        // The mesh itself has to face the sun too, or bumps would shine at
        // night.
        let open = smoothstep(-0.02, 0.08, dot(flat_normal, to_sun));
        let shade = sun_shadow(world, flat_normal, to_sun, pixel) * cloud_shade(body, noise, wrap, from_middle) * open;
        // Ground is rough all the way down and looks flatter than a plain
        // matte ball does (Oren and Nayar, the short form).
        let s2 = 0.35;
        let a = 1.0 - 0.5 * s2 / (s2 + 0.33);
        let b = 0.45 * s2 / (s2 + 0.09);
        let nv = saturate(dot(normal, to_eye));
        let s = dot(to_sun, to_eye) - facing * nv;
        let t = select(1.0, max(facing, nv), s > 0.0);
        let matte = color / PI * (a + b * s / max(t, 1e-3));
        let h = normalize(to_sun + to_eye);
        let nh = saturate(dot(normal, h));
        let al = rough * rough;
        let d = al * al / (PI * pow(nh * nh * (al * al - 1.0) + 1.0, 2.0));
        let shine = 0.03 * d * 0.25 / max(mix(facing * nv, 1.0, al), 0.05);
        direct = sunlight * facing * shade * (matte + shine);
    }
    // The sky from above, and the ground's own light from below.
    let open_up = 0.5 + 0.5 * dot(normal, up);
    let bounce = (sunlight * saturate(high) + sky) * 0.16 * (1.0 - open_up);
    let ambient = color / PI * (sky * open_up + bounce);

    var light = direct + ambient + lamps(world, normal, flat_normal, to_eye, color, rough, pixel);
    light *= view_bindings::view.exposure;
    if which.y > 0.5 {
        light = mix(light, level_color(which.z) * (0.25 + 0.75 * saturate(dot(flat_normal, to_eye))), 0.6);
    }
    var pbr = pbr_input_new();
    pbr.frag_coord = in.position;
    pbr.world_position = world;
    pbr.world_normal = flat_normal;
    pbr.N = normal;
    pbr.V = to_eye;
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, vec4<f32>(min(light, vec3<f32>(60000.0)), 1.0));
    return out;
}
