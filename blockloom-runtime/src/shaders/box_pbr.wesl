@if(LOOM_BOX_MAPS)
import bevy_pbr::render::pbr_bindings::{
    base_color_texture as albedo_texture, base_color_sampler as albedo_sampler,
    metallic_roughness_texture as roughness_texture, metallic_roughness_sampler as roughness_sampler,
};
import bevy_pbr::decal::clustered::apply_decals;
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_lighting::perceptualRoughnessToRoughness,
};
import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::mesh_functions::get_world_from_local;
import blockloom::texturing::{
    SurfaceGlobals, MaskUniforms, DetailUniforms, sample_uv, triplanar, triplanar_normal,
    triplanar_weights, slope_degrees, macro_noise, macro_tint, blend_detail, apply_masks_with_state, lasting_state,
    wetness_at, blend_debug,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> scale_offset: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<uniform> options: vec4<f32>;
@if(!LOOM_BOX_MAPS)
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var albedo_texture: texture_2d<f32>;
@if(!LOOM_BOX_MAPS)
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var albedo_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var normal_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var normal_sampler: sampler;
@if(!LOOM_BOX_MAPS)
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var roughness_texture: texture_2d<f32>;
@if(!LOOM_BOX_MAPS)
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var roughness_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var<uniform> masks: MaskUniforms;
@group(constants::MATERIAL_BIND_GROUP) @binding(109) var<uniform> detail: DetailUniforms;
@group(constants::MATERIAL_BIND_GROUP) @binding(110) var macro_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(111) var macro_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(112) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(113) var detail_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(114) var<storage, read> globals: SurfaceGlobals;

fn rotate(v: vec2<f32>) -> vec2<f32> {
    let c = cos(options.x);
    let s = sin(options.x);
    return vec2<f32>(v.x * c - v.y * s, v.x * s + v.y * c);
}

fn projected_uv(uv: vec2<f32>) -> vec2<f32> {
    return rotate(uv * scale_offset.xy) + scale_offset.zw;
}

// A derivative carried through `projected_uv` (no offset).
fn projected_grad(g: vec2<f32>) -> vec2<f32> {
    return rotate(g * scale_offset.xy);
}

// One map box-projected on the three planes, each lookup optionally hex-tiled.
fn box_sample(
    t: texture_2d<f32>,
    s: sampler,
    pos: vec3<f32>,
    gx: vec3<f32>,
    gy: vec3<f32>,
    w: vec3<f32>,
) -> vec4<f32> {
    let stochastic = detail.tiling.x > 0.5;
    let contrast = detail.tiling.y;
    return sample_uv(t, s, projected_uv(pos.yz), projected_grad(gx.yz), projected_grad(gy.yz), stochastic, contrast) * w.x
        + sample_uv(t, s, projected_uv(pos.xz), projected_grad(gx.xz), projected_grad(gy.xz), stochastic, contrast) * w.y
        + sample_uv(t, s, projected_uv(pos.xy), projected_grad(gx.xy), projected_grad(gy.xy), stochastic, contrast) * w.z;
}

// What `map_flags` in materials.rs says of the maps.
const NORMAL: u32 = 1u;
const ROUGH: u32 = 2u;
const METAL: u32 = 4u;
const OCCLUSION: u32 = 8u;
const SAID: u32 = 16u;
const GREEN_DOWN: u32 = 32u;
const UPRIGHT: u32 = 64u;
const OBJECT: u32 = 128u;

// One picture on a surface: where in it this pixel is, and the directions in
// the world its two sides run in. Images run down, so `v` is down the image.
struct Lay {
    uv: vec2<f32>,
    gx: vec2<f32>,
    gy: vec2<f32>,
    u: vec3<f32>,
    v: vec3<f32>,
}

fn lay(pos: vec3<f32>, gx: vec3<f32>, gy: vec3<f32>, u: vec3<f32>, v: vec3<f32>, shift: f32) -> Lay {
    return Lay(
        projected_uv(vec2(dot(pos, u), dot(pos, v))) + shift,
        projected_grad(vec2(dot(gx, u), dot(gx, v))),
        projected_grad(vec2(dot(gy, u), dot(gy, v))),
        u,
        v,
    );
}

fn laid(t: texture_2d<f32>, s: sampler, at: ptr<function, array<Lay, 3>>, w: vec3<f32>) -> vec4<f32> {
    let hex = detail.tiling.x > 0.5;
    var out = vec4<f32>(0.0);
    for (var i = 0; i < 3; i++) {
        if (w[i] > 0.0) {
            out += sample_uv(t, s, (*at)[i].uv, (*at)[i].gx, (*at)[i].gy, hex, detail.tiling.y) * w[i];
        }
    }
    return out;
}

// How far a normal map leans, as a direction in the world, whatever way the
// picture was turned.
fn relief(sampled: vec3<f32>, flags: u32, u: vec3<f32>, v: vec3<f32>) -> vec3<f32> {
    let m = sampled * 2.0 - 1.0;
    let c = cos(options.x);
    let s = sin(options.x);
    let right = u * c - v * s;
    let down = u * s + v * c;
    let y = select(-m.y, m.y, (flags & GREEN_DOWN) != 0u);
    return right * m.x + down * y;
}

@group(constants::MATERIAL_BIND_GROUP) @binding(116) var lasting_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(117) var wet_texture: texture_2d<f32>;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, is_front);
    let world = in.world_position.xyz;
    let n = normalize(pbr.world_normal);
    let pos = world * options.y;
    let gx = dpdx(pos);
    let gy = dpdy(pos);
    let wgx = dpdx(world);
    let wgy = dpdy(world);
    let w = triplanar_weights(n, 4.0);
    let projected = options.y > 0.0;
    var uv = vec2<f32>(0.0);
    var ugx = vec2<f32>(0.0);
    var ugy = vec2<f32>(0.0);
    @if(VERTEX_UVS_A) {
        uv = projected_uv(in.uv);
        ugx = dpdx(uv);
        ugy = dpdy(uv);
    }

    let flags = u32(options.w + 0.5);
    var open = 1.0;
    if ((flags & SAID) != 0u) {
        // What the maps hold is known, so all of it is drawn.
        var at: array<Lay, 3>;
        var weights = vec3<f32>(1.0, 0.0, 0.0);
        if (projected) {
            var own = pos;
            var dx = gx;
            var dy = gy;
            var face = n;
            var axes = mat3x3<f32>(vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 1.0));
            var shift = 0.0;
            if ((flags & OBJECT) != 0u) {
                let model = get_world_from_local(in.instance_index);
                axes = mat3x3<f32>(normalize(model[0].xyz), normalize(model[1].xyz), normalize(model[2].xyz));
                own = (world - model[3].xyz) * axes * options.y;
                dx = gx * axes;
                dy = gy * axes;
                face = normalize(n * axes);
                // The picture's middle is the object's.
                shift = 0.5;
            }
            weights = triplanar_weights(face, 4.0);
            let side = select(vec3<f32>(-1.0), vec3<f32>(1.0), face >= vec3<f32>(0.0));
            if ((flags & UPRIGHT) != 0u) {
                at[0] = lay(own, dx, dy, vec3(0.0, 0.0, -side.x), vec3(0.0, -1.0, 0.0), shift);
                at[1] = lay(own, dx, dy, vec3(side.y, 0.0, 0.0), vec3(0.0, 0.0, 1.0), shift);
                at[2] = lay(own, dx, dy, vec3(side.z, 0.0, 0.0), vec3(0.0, -1.0, 0.0), shift);
            } else {
                at[0] = lay(own, dx, dy, vec3(0.0, 1.0, 0.0), vec3(0.0, 0.0, 1.0), shift);
                at[1] = lay(own, dx, dy, vec3(1.0, 0.0, 0.0), vec3(0.0, 0.0, 1.0), shift);
                at[2] = lay(own, dx, dy, vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0), shift);
            }
            for (var i = 0; i < 3; i++) {
                at[i].u = axes * at[i].u;
                at[i].v = axes * at[i].v;
            }
        } else {
            at[0] = Lay(uv, ugx, ugy, vec3(1.0, 0.0, 0.0), vec3(0.0, 1.0, 0.0));
            @if(VERTEX_UVS_A) {
                // Which way the picture runs over the surface, from how it
                // moves between neighbouring pixels.
                let tx = dpdx(in.uv);
                let ty = dpdy(in.uv);
                let turn = select(-1.0, 1.0, tx.x * ty.y - tx.y * ty.x >= 0.0);
                var u = (wgx * ty.y - wgy * tx.y) * turn;
                var v = (wgy * tx.x - wgx * ty.x) * turn;
                @if(VERTEX_TANGENTS) {
                    u = in.world_tangent.xyz;
                    v = -in.world_tangent.w * cross(in.world_normal, in.world_tangent.xyz);
                }
                u -= n * dot(n, u);
                v -= n * dot(n, v);
                at[0].u = u / max(length(u), 1e-20);
                at[0].v = v / max(length(v), 1e-20);
            }
        }
        if (options.z > 0.5) {
            pbr.material.base_color *= laid(albedo_texture, albedo_sampler, &at, weights);
        }
        if ((flags & (ROUGH | METAL | OCCLUSION)) != 0u) {
            let map = laid(roughness_texture, roughness_sampler, &at, weights);
            if ((flags & ROUGH) != 0u) {
                pbr.material.perceptual_roughness *= map.g;
            }
            if ((flags & METAL) != 0u) {
                pbr.material.metallic *= map.b;
            }
            if ((flags & OCCLUSION) != 0u) {
                open = map.r;
                pbr.diffuse_occlusion = min(pbr.diffuse_occlusion, vec3<f32>(open));
            }
        }
        if ((flags & NORMAL) != 0u) {
            let hex = detail.tiling.x > 0.5;
            var sum = vec3<f32>(0.0);
            for (var i = 0; i < 3; i++) {
                if (weights[i] <= 0.0) {
                    continue;
                }
                let map = sample_uv(normal_texture, normal_sampler, at[i].uv, at[i].gx, at[i].gy, hex, detail.tiling.y).xyz;
                let lean = relief(map, flags, at[i].u, at[i].v);
                let rise = max(map.z * 2.0 - 1.0, 0.0);
                sum += (lean + n * rise) * weights[i];
            }
            pbr.N = normalize(sum - n * min(dot(sum, n), 0.0) + n * 1e-4);
        }
    } else {
        if (options.z > 0.5) {
            var color: vec4<f32>;
            if (projected) {
                color = box_sample(albedo_texture, albedo_sampler, pos, gx, gy, w);
            } else {
                color = sample_uv(albedo_texture, albedo_sampler, uv, ugx, ugy, detail.tiling.x > 0.5, detail.tiling.y);
            }
            pbr.material.base_color *= color;
        }
        if ((flags & ROUGH) != 0u) {
            if (projected) {
                pbr.material.perceptual_roughness *= box_sample(roughness_texture, roughness_sampler, pos, gx, gy, w).g;
            } else {
                pbr.material.perceptual_roughness *= sample_uv(roughness_texture, roughness_sampler, uv, ugx, ugy, detail.tiling.x > 0.5, detail.tiling.y).g;
            }
        }
        if ((flags & NORMAL) != 0u) {
            let stochastic = detail.tiling.x > 0.5;
            let contrast = detail.tiling.y;
            let nx = sample_uv(normal_texture, normal_sampler, projected_uv(pos.yz), projected_grad(gx.yz), projected_grad(gy.yz), stochastic, contrast).xyz * 2.0 - 1.0;
            let ny = sample_uv(normal_texture, normal_sampler, projected_uv(pos.xz), projected_grad(gx.xz), projected_grad(gy.xz), stochastic, contrast).xyz * 2.0 - 1.0;
            let nz = sample_uv(normal_texture, normal_sampler, projected_uv(pos.xy), projected_grad(gx.xy), projected_grad(gy.xy), stochastic, contrast).xyz * 2.0 - 1.0;
            let sign_n = sign(pbr.world_normal);
            pbr.N = normalize(vec3<f32>(nx.z * sign_n.x, nx.x, nx.y) * w.x
                              + vec3<f32>(ny.x, ny.z * sign_n.y, ny.y) * w.y
                              + vec3<f32>(nz.x, nz.y, nz.z * sign_n.z) * w.z);
        }
    }

    // Macro variation breaks up repeats at a scale the tiles can't.
    if (detail.tiling.z > 0.0) {
        var v: f32;
        if (detail.detail.w > 0.5) {
            v = triplanar(macro_texture, macro_sampler, world, wgx, wgy, w, detail.tiling.w, false, 0.0).r;
        } else {
            v = macro_noise(world.xz + world.y * vec2<f32>(0.37, 0.71), detail.tiling.w);
        }
        pbr.material.base_color = vec4<f32>(pbr.material.base_color.rgb * macro_tint(v, detail.tiling.z), pbr.material.base_color.a);
    }
    // Micro detail normals up close.
    if (detail.detail.x > 0.0) {
        let d = triplanar_normal(detail_texture, detail_sampler, world, wgx, wgy, n, w, detail.detail.y, false, 0.0);
        let distance = length(view.world_position.xyz - world);
        pbr.N = blend_detail(pbr.N, d, n, detail.detail.x, distance, detail.detail.z);
    }

    let masked = apply_masks_with_state(
        pbr.material.base_color.rgb,
        pbr.material.perceptual_roughness,
        slope_degrees(n),
        world.y,
        0.0,
        masks,
        globals,
        lasting_state(world,globals.surface_frame,lasting_texture),
        wetness_at(world,globals.wet_frame,wet_texture),
    );
    pbr.material.base_color = vec4<f32>(masked.albedo, pbr.material.base_color.a);
    pbr.material.perceptual_roughness = masked.roughness;
    if (open < 1.0) {
        // Metal gives back no diffuse light, so a crevice in it has to lose
        // reflections of the sky instead. Lagarde and Rousiers 2014, as the
        // renderer does it for screen-space occlusion.
        let facing = max(dot(pbr.N, pbr.V), 1e-4);
        let rough = perceptualRoughnessToRoughness(pbr.material.perceptual_roughness);
        let shine = saturate(pow(facing + open, exp2(-16.0 * rough - 1.0)) - 1.0 + open);
        pbr.specular_occlusion = min(pbr.specular_occlusion, shine);
    }

    var out: FragmentOutput;
    if (globals.weather.z > 0.5) {
        out.color = vec4<f32>(vec3<f32>(0.2) + blend_debug(vec4<f32>(0.0), masked.coverage), 1.0);
        return out;
    }
    apply_decals(&pbr);
    out.color = main_pass_post_lighting_processing(pbr, apply_pbr_lighting(pbr));
    return out;
}
