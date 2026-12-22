// Realtime path tracing: every pixel sends fresh paths from its G-buffer
// surface each frame, through Solari's traced world. Each vertex samples one
// light (the sun or a glowing triangle) and the BRDF, weighted against each
// other by multiple importance sampling; a path that escapes sees the sky.
// No cache and no reuse, so it is unbiased and noisy; the denoiser follows.

import bevy_core_pipeline::tonemapping::tonemapping_luminance as luminance;
import bevy_pbr::render::utils::rand_f;
import bevy_render::view::View;
import bevy_solari::realtime::gbuffer_utils::gpixel_resolve;
import bevy_solari::scene::brdf::{brdf_pdf, evaluate_and_sample_brdf, evaluate_brdf, F_AB};
import bevy_solari::scene::sampling::{power_heuristic, random_emissive_light_pdf, sample_environment_map_light, sample_random_light};
import bevy_solari::scene::bindings::{MIRROR_ROUGHNESS_THRESHOLD, RAY_T_MAX, RAY_T_MIN, ResolvedMaterial, resolve_ray_hit_full, trace_ray};

enable wgpu_ray_query;

// `PathUniforms`, field for field.
struct PathUniforms {
    paths: u32,
    bounces: u32,
    frame: u32,
    _padding: u32,
}

@group(1) @binding(0) var view_output: texture_storage_2d<rgba16float, write>;
@group(1) @binding(1) var gbuffer: texture_2d<u32>;
@group(1) @binding(2) var depth_buffer: texture_depth_2d;
@group(1) @binding(3) var<uniform> view: View;
@group(1) @binding(4) var<uniform> settings: PathUniforms;

@compute @workgroup_size(8, 8, 1)
fn trace_paths(@builtin(global_invocation_id) global_id: vec3<u32>) {
    if any(global_id.xy >= vec2<u32>(view.main_pass_viewport.zw)) { return; }
    let depth = textureLoad(depth_buffer, global_id.xy, 0);
    if depth == 0.0 { return; }

    let pixel_index = global_id.x + global_id.y * u32(view.main_pass_viewport.z);
    var rng = pixel_index + settings.frame * 5782582u;

    let surface = gpixel_resolve(textureLoad(gbuffer, global_id.xy, 0), depth, global_id.xy, view.main_pass_viewport.zw, view.world_from_clip);
    let wo = normalize(view.world_position - surface.world_position);

    var radiance = vec3(0.0);
    for (var i = 0u; i < settings.paths; i++) {
        let path = trace_path(surface.world_position, surface.world_normal, wo, surface.material, settings.bounces, &rng);
        // A degenerate sample is dropped rather than poisoning the frame.
        let exponent = bitcast<vec3<u32>>(path) & vec3(0x7f800000u);
        if all(exponent != vec3(0x7f800000u)) { radiance += path; }
    }
    radiance = radiance / f32(max(settings.paths, 1u)) + surface.material.emissive;
    textureStore(view_output, global_id.xy, vec4(radiance * view.exposure, 1.0));
}
