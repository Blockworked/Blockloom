// The window beside a headset: what one eye saw, filling the window. The eye's
// picture is another shape, so its sides or its top and bottom are cut off.

import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

@group(0) @binding(0) var eye: texture_2d<f32>;
@group(0) @binding(1) var smooth_sampler: sampler;

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let window = in.position.xy / max(in.uv, vec2(1e-6));
    let picture = vec2<f32>(textureDimensions(eye));
    let shape = (window.x * picture.y) / (window.y * picture.x);
    let shown = vec2(min(shape, 1.0), min(1.0 / shape, 1.0));
    let at = (in.uv - 0.5) * shown + 0.5;
    return vec4(textureSampleLevel(eye, smooth_sampler, at, 0.0).rgb, 1.0);
}
