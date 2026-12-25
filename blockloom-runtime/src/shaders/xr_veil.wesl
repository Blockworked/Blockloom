// What is drawn over a headset player's view: a colour over all of it, and a
// dark ring that closes in from the edges. Worked out by direction from the
// head, so both eyes agree on where the ring is.

import bevy_pbr::render::{forward_io::VertexOutput, mesh_view_bindings::view};

// rgb linear, a how much of the view it hides.
@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> color: vec4<f32>;
// xyz the way the head faces, w how much of the view the ring takes.
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var<uniform> ring: vec4<f32>;

// Half the angle left clear, with no ring and at its strongest, and how wide
// its soft edge is.
const OPEN: f32 = 1.05;
const CLOSED: f32 = 0.38;
const SOFT: f32 = 0.22;

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let along = normalize(in.world_position.xyz - view.world_position.xyz);
    let angle = acos(clamp(dot(along, ring.xyz), -1.0, 1.0));
    let edge = mix(OPEN, CLOSED, ring.w);
    let dark = smoothstep(edge, edge + SOFT, angle) * step(0.001, ring.w);
    // The ring is black, over the colour.
    let hidden = 1.0 - (1.0 - color.a) * (1.0 - dark);
    let rgb = color.rgb * color.a * (1.0 - dark) / max(hidden, 0.0001);
    return vec4(rgb, hidden);
}
