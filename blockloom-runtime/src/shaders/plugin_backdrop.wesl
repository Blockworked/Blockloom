// A plugin's picture where the sky would be, looked up by direction so that
// a camera that turned since the picture was made still sees it in place.

import bevy_render::view::View;
import bevy_pbr::render::utils::coords_to_viewport_uv;

struct Picture {
    // Each axis over the picture's half size, so a dot is a screen place.
    right: vec4<f32>,
    up: vec4<f32>,
    forward: vec4<f32>,
    // Width, height.
    size: vec4<u32>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var<uniform> picture: Picture;
@group(0) @binding(2) var<storage, read> pixels: array<u32>;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let clip = vec2<f32>(f32(index & 1u), f32((index >> 1u) & 1u)) * 4.0 - vec2<f32>(1.0);
    return vec4<f32>(clip, 0.0, 1.0);
}

fn pixel(at: vec2<i32>) -> vec3<f32> {
    let last = vec2<i32>(picture.size.xy) - 1;
    let p = vec2<u32>(clamp(at, vec2<i32>(0), last));
    let word = pixels[p.y * picture.size.x + p.x];
    let color = (vec3<u32>(word) >> vec3<u32>(0u, 9u, 18u)) & vec3<u32>(511u);
    return vec3<f32>(color) * exp2(f32(word >> 27u) - 24.0);
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = coords_to_viewport_uv(position.xy, view.main_pass_viewport);
    let clip = view.view_from_clip
        * vec4<f32>(uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0), 1.0, 1.0);
    let dir = (view.world_from_view * vec4<f32>(clip.xyz / clip.w, 0.0)).xyz;
    let ahead = max(dot(dir, picture.forward.xyz), 1e-6);
    let across = vec2<f32>(dot(dir, picture.right.xyz), -dot(dir, picture.up.xyz)) / ahead;
    let at = (across * 0.5 + 0.5) * vec2<f32>(picture.size.xy) - 0.5;
    let low = floor(clamp(at, vec2<f32>(-1.0), vec2<f32>(picture.size.xy)));
    let part = clamp(at - low, vec2<f32>(0.0), vec2<f32>(1.0));
    let i = vec2<i32>(low);
    let color = mix(
        mix(pixel(i), pixel(i + vec2<i32>(1, 0)), part.x),
        mix(pixel(i + vec2<i32>(0, 1)), pixel(i + vec2<i32>(1, 1)), part.x),
        part.y,
    );
    return vec4<f32>(min(color * picture.forward.w * view.exposure, vec3<f32>(60000.0)), 1.0);
}
