// A standard surface whose base color also reads one layer of a texture
// array: uv_a tiles, uv_b.x names the layer, uv_b.y sets the lighting grid.
import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
};
@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::{io::VertexOutput, bindings as prepass_bindings},
    deferred::functions::deferred_output,
    render::mesh_view_bindings::view,
};
// A depth-only prepass writes no color target, so it has no output struct.
@if(PREPASS_PIPELINE && PREPASS_FRAGMENT)
import bevy_pbr::prepass::io::FragmentOutput;
@if(!PREPASS_PIPELINE)
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var layers: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var layers_sampler: sampler;

fn texel(in: VertexOutput) -> vec4<f32> {
    var color = vec4<f32>(1.0);
    @if(VERTEX_UVS_A && VERTEX_UVS_B) {
        color = textureSample(layers, layers_sampler, in.uv, i32(round(in.uv_b.x)));
    }
    return color;
}

// Project the UV texel centre back onto the face, including rotated and mirrored tiles.
@if(!PREPASS_PIPELINE && VERTEX_UVS_A && VERTEX_UVS_B)
fn light_position(p: vec3<f32>, uv: vec2<f32>, count: f32) -> vec3<f32> {
    let dx = dpdxFine(uv);
    let dy = dpdyFine(uv);
    let px = dpdxFine(p);
    let py = dpdyFine(p);
    let det = dx.x * dy.y - dx.y * dy.x;
    let n = round(count);
    if n < 1.0 || abs(det) < 1e-12 { return p; }
    let offset = (vec2<f32>(0.5) - fract(uv * n)) / n;
    let x = offset.x * dy.y - offset.y * dy.x;
    let y = offset.y * dx.x - offset.x * dx.y;
    return p + (px * x + py * y) / det;
}

// The depth-only prepass, with shadows: a cutout still cuts its holes.
@if(PREPASS_PIPELINE && !PREPASS_FRAGMENT)
@fragment
fn fragment(in: VertexOutput) {
    var alpha = texel(in).a;
    @if(VERTEX_COLORS) {
        alpha *= in.color.a;
    }
    @if(MAY_DISCARD) {
        if alpha < 0.5 {
            discard;
        }
    }
}

@if(!PREPASS_PIPELINE || PREPASS_FRAGMENT)
@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    // The depth and normal prepass only needs the cutout's holes.
    @if(PREPASS_PIPELINE && !DEFERRED_PREPASS) {
        var alpha = texel(in).a;
        @if(VERTEX_COLORS) {
            alpha *= in.color.a;
        }
        @if(MAY_DISCARD) {
            if alpha < 0.5 {
                discard;
            }
        }
        var out: FragmentOutput;
        @if(NORMAL_PREPASS) {
            out.normal = vec4(in.world_normal * 0.5 + vec3(0.5), 1.0);
        }
        @if(UNCLIPPED_DEPTH_ORTHO_EMULATION) {
            out.frag_depth = in.unclipped_depth;
        }
        @if(MOTION_VECTOR_PREPASS) {
            let now = view.unjittered_clip_from_world * in.world_position;
            let then = prepass_bindings::previous_view_uniforms.unjittered_clip_from_world
                * in.previous_world_position;
            out.motion_vector = (now.xy / now.w - then.xy / then.w) * vec2(0.5, -0.5);
        }
        return out;
    }
    @if(!PREPASS_PIPELINE || DEFERRED_PREPASS) {
        var lit = in;
        @if(!PREPASS_PIPELINE && VERTEX_UVS_A && VERTEX_UVS_B) {
            lit.world_position = vec4<f32>(light_position(in.world_position.xyz, in.uv, in.uv_b.y), 1.0);
        }
        var pbr = pbr_input_from_standard_material(lit, is_front);
        pbr.material.base_color *= texel(in);
        pbr.material.base_color = alpha_discard(pbr.material.flags, pbr.material.alpha_cutoff, pbr.material.base_color);
        @if(PREPASS_PIPELINE) {
            return deferred_output(in, pbr);
        }
        @if(!PREPASS_PIPELINE) {
            var out: FragmentOutput;
            out.color = main_pass_post_lighting_processing(pbr, apply_pbr_lighting(pbr));
            return out;
        }
    }
}
