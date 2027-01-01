
// This module is appended to pbr_functions. Only coated draws bind the stops.
@if(LOOM_FINISH)
struct LoomFinish {
    low: vec4<f32>,
    mid: vec4<f32>,
    high: vec4<f32>,
    axis: vec4<f32>,
}
@if(LOOM_FINISH)
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> loom_finish: LoomFinish;
@if(LOOM_FINISH)
var<private> loom_grain: vec3<f32>;
@if(LOOM_FINISH)
var<private> loom_width: vec2<f32>;

// Compute derivatives before discard and divergent light loops.
@if(LOOM_FINISH)
fn loom_prepare(p: pbr_types::PbrInput, model: mat4x4<f32>) -> bool {
    let a = (model * vec4<f32>(loom_finish.axis.xy, 0.0, 0.0)).xyz;
    let unit = a * inverseSqrt(max(dot(a,a), 1e-10));
    loom_grain = unit - p.N * dot(unit,p.N);
    loom_width = vec2<f32>(length(fwidth(p.N)) + length(fwidth(p.V)), length(fwidth(p.world_position.xyz)));
    return loom_finish.axis.w < 0.5;
}

@if(LOOM_FINISH)
fn loom_response(p: pbr_types::PbrInput, delta: vec3<f32>, local_source: bool) -> vec3<f32> {
    let inv = inverseSqrt(max(dot(delta,delta),1e-8));
    let l = delta * inv;
    let h = p.V + l;
    let h2 = dot(h,h);
    let half_dir = h * inverseSqrt(max(h2,1e-6));
    let f = loom_finish;
    let view_angle = 1.0 - saturate(dot(p.N,p.V));
    let separation = 1.0 - saturate(dot(p.V,half_dir));
    let u = mix(view_angle, separation, f.axis.z);
    // Squared projection is invariant under axis reversal and continuous at the pole.
    let d = dot(loom_grain,mix(p.V,half_dir,f.axis.z));
    let t = mix(u, saturate(3.0*d*d), f.high.w);
    let weights = saturate(vec2<f32>(t/f.mid.w,(t-f.mid.w)/(1.0-f.mid.w)));
    // Debug comparison uses the same two intervals, directions and colors.
    @if(LOOM_COSINE)
    let blend = 0.5 - 0.5*cos(3.14159265*weights);
    @else
    let blend = weights;
    let left = mix(f.low.rgb,f.mid.rgb,blend.x);
    let ramp = mix(left,f.high.rgb,blend.y);
    let variation = loom_width.x + select(0.0, loom_width.y * inv, local_source) * f.axis.z;
    let fade = (1.0-smoothstep(0.04,0.35,variation)) * smoothstep(0.001,0.05,h2);
    let weight = f.low.w * fade * (1.0-0.6*saturate(p.material.perceptual_roughness));
    return mix(vec3<f32>(1.0),ramp,weight);
}
