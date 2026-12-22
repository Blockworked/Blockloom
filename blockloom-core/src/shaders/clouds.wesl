// Shared cloud density and lighting parameters.
struct CloudUniforms {
    world_from_clip: mat4x4<f32>,
    previous_clip: mat4x4<f32>,
    camera: vec4<f32>,
    previous_camera: vec4<f32>,
    layer: vec4<f32>,
    shape: vec4<f32>,
    detail: vec4<f32>,
    profile: vec4<f32>,
    phase: vec4<f32>,
    lighting: vec4<f32>,
    sun: vec4<f32>,
    sun_color: vec4<f32>,
    moon: vec4<f32>,
    moon_color: vec4<f32>,
    drift: vec4<f32>,
    erosion_drift: vec4<f32>,
    shear: vec4<f32>,
    screen: vec4<f32>,
    steps: vec4<u32>,
    shadow: vec4<f32>,
    previous_drift: vec4<f32>,
    // Single-bind stacked noise atlas: each page's XY scale into the
    // shared image plus its depth slab (offset, extent) in 0-1. The shape
    // and detail volumes live in one 3D texture, so the march and the
    // shadow pass bind once instead of once per volume.
    noise_shape: vec4<f32>,
    noise_detail: vec4<f32>,
    // Blockiness, step size (m), edge softness, temporal reuse (0/1).
    style: vec4<f32>,
    // Linear sky-light tint at the top (rgb) and the sun multiplier (w).
    top_tint: vec4<f32>,
    // Linear sky-light tint at the base (rgb).
    underside_tint: vec4<f32>,
}
// Whether the march covers one pixel of each 2x2 this frame, and which.
fn sparse_march(c: CloudUniforms) -> bool {
    return c.style.w > 0.5 && c.previous_camera.w > 0.0;
}
fn sparse_corner(c: CloudUniforms) -> vec2<i32> {
    let phase = u32(c.camera.w) % 4u;
    return vec2<i32>(vec2<u32>((phase ^ (phase >> 1u)) & 1u, phase & 1u));
}
// Where a ray enters and leaves the cloud slab, short of the scene. Empty
// when it never does.
fn slab_span(c: CloudUniforms, ray: vec3<f32>, scene_distance: f32) -> vec2<f32> {
    if abs(ray.y) < 0.00001 { return vec2<f32>(0.0); }
    let a = (c.layer.x - c.camera.y) / ray.y;
    let b = (c.layer.y - c.camera.y) / ray.y;
    let start = max(min(a, b), 0.0);
    return select(vec2<f32>(start, min(max(a, b), scene_distance)), vec2<f32>(0.0), start > 200000.0);
}
fn atlas_uv(q: vec3<f32>, page: vec4<f32>, dims: vec3<f32>) -> vec3<f32> {
    // Pages share one atlas with no gutter between them, so clamp the
    // sample half a texel inside the page: linear filtering at the wrap
    // would otherwise read the neighbouring page and step the density
    // along every tile boundary plane. The bake wraps its lattice, so the
    // clamped edges still meet seamlessly.
    let origin = vec3<f32>(0.0, 0.0, page.z * dims.z);
    let size = vec3<f32>(page.xy * dims.xy, page.w * dims.z);
    let half = vec3<f32>(0.5);
    let local = clamp(fract(q) * size, half, max(size - half, half));
    return (origin + local) / dims;
}
// How far a sample's footprint (metres: the march step or the pixel's width
// there, whichever is wider) outgrows a feature: 0 resolves it, 1 has lost it.
fn lost(footprint: f32, feature: f32) -> f32 {
    return smoothstep(0.5, 2.0, footprint / max(feature, 1.0));
}
// Mean of the erosion channels, what a filtered-out detail settles to.
const EROSION_MEAN = 0.45;
// The lattice rides the cloud drift, with its layers resting on the slab
// base so the bottom row of cells is whole.
fn lattice_origin(c: CloudUniforms) -> vec3<f32> {
    return c.drift.xyz + vec3<f32>(0.0, c.layer.x, 0.0);
}
// Snaps a point towards a lattice of `size` metres that drifts with the
// clouds, so steps ride with the shape instead of swimming over it.
fn snap(p: vec3<f32>, c: CloudUniforms, size: f32) -> vec3<f32> {
    let origin = lattice_origin(c);
    let q = (p - origin) / size;
    let cell = floor(q);
    let w = max(c.style.z * 0.5, 0.001);
    let t = smoothstep(vec3<f32>(0.5 - w), vec3<f32>(0.5 + w), q - cell);
    return (cell + t) * size + origin;
}
// Distance along `ray` from `p` to where it leaves its lattice cell.
fn cell_exit(p: vec3<f32>, ray: vec3<f32>, c: CloudUniforms, size: f32) -> f32 {
    let q = (p - lattice_origin(c)) / size + sign(ray) * 0.0005;
    let wall = floor(q) + step(vec3<f32>(0.0), ray);
    let t = select(vec3<f32>(1e9), (wall - q) / ray, abs(ray) > vec3<f32>(1e-6));
    return max(min(t.x, min(t.y, t.z)) * size, size * 0.001);
}
// Steps stay at least about six pixels wide so they read: past that the
// lattice doubles, up to 16x, cross-fading between octaves so nothing
// jumps. Further out it fades back to smooth rather than aliasing.
fn step_amount(c: CloudUniforms, cone: f32) -> f32 {
    return c.style.x * (1.0 - lost(cone, c.style.y * 8.0));
}
fn step_level(c: CloudUniforms, cone: f32) -> f32 {
    return clamp(log2(max(cone * 6.0 / c.style.y, 1.0)), 0.0, 4.0);
}
// The lattice cell a pixel of this cone lands in, in metres.
fn step_cell(c: CloudUniforms, cone: f32) -> f32 {
    return c.style.y * exp2(floor(step_level(c, cone)));
}
fn stepped(p: vec3<f32>, c: CloudUniforms, cone: f32) -> vec3<f32> {
    let amount = step_amount(c, cone);
    if amount <= 0.0 { return p; }
    let level = step_level(c, cone);
    let near = c.style.y * exp2(floor(level));
    let snapped = mix(snap(p, c, near), snap(p, c, near * 2.0), fract(level));
    return mix(p, snapped, amount);
}
fn density(at: vec3<f32>, c: CloudUniforms, noise_tex: texture_3d<f32>, repeat: sampler, footprint: f32) -> f32 {
    return styled_density(at, c, noise_tex, repeat, footprint, footprint);
}
// `cone` is what one pixel covers, apart from the march step, so the lattice
// fades by screen size alone and looks the same at every quality.
fn styled_density(at: vec3<f32>, c: CloudUniforms, noise_tex: texture_3d<f32>, repeat: sampler, footprint: f32, cone: f32) -> f32 {
    let p = stepped(at, c, cone);
    let h = (p.y-c.layer.x) / (c.layer.y-c.layer.x);
    if h <= 0.0 || h >= 1.0 || c.shape.x <= 0.0 { return 0.0; }
    let dims = vec3<f32>(textureDimensions(noise_tex));
    let q = (p-c.drift.xyz-vec3<f32>(c.shear.x,0.0,c.shear.y)*h) / c.layer.z;
    let n = textureSampleLevel(noise_tex,repeat,atlas_uv(q,c.noise_shape,dims),0.0);
    // Past what the march can resolve, soften the shape's edges towards a
    // plain ramp (its finest octave is a 32nd of the tile) instead of
    // aliasing, and let erosion settle to its mean.
    let soft = lost(footprint, c.layer.z / 32.0);
    let cover = clamp(c.shape.x + c.profile.x*c.shape.z*smoothstep(0.55,1.0,h),0.0,1.0);
    let base = smoothstep(mix(c.shape.w,0.0,soft),mix(c.detail.w,1.0,soft),clamp((n.x-(1.0-cover))/max(cover,0.001),0.0,1.0));
    let top = mix(0.35,1.0,c.shape.z);
    let height = smoothstep(0.0,c.profile.y,h)*(1.0-smoothstep(top-c.profile.z,top,h));
    let blocky = step_amount(c, cone);
    let edge = 0.01 + c.style.z * 0.15;
    // Erosion only takes density away, so clear air can skip its three samples.
    if base * height <= 0.0 && (blocky <= 0.0 || edge <= 0.12) { return 0.0; }
    var e = vec3<f32>(EROSION_MEAN);
    let kept = 1.0 - lost(footprint, c.layer.z / max(c.detail.x,0.001) / 8.0);
    if kept > 0.0 {
        let dq=(p-c.erosion_drift.xyz)*c.detail.x/c.layer.z;
        let curl=textureSampleLevel(noise_tex,repeat,atlas_uv(dq.yzx,c.noise_detail,dims),0.0).yzx-textureSampleLevel(noise_tex,repeat,atlas_uv(dq.zxy,c.noise_detail,dims),0.0).zxy;
        e = mix(e,textureSampleLevel(noise_tex,repeat,atlas_uv(dq+curl*0.15,c.noise_detail,dims),0.0).xyz,kept);
    }
    let erosion = dot(e,vec3<f32>(0.625,0.25,0.125))*c.detail.y*mix(0.5,1.0,c.shape.z);
    var shaped = max(base*height-erosion*(1.0-base*0.5),0.0);
    // Stepped cells are mostly full or empty, or the thin cells at a bank's
    // edge stack through the slab and blur the steps away.
    if blocky > 0.0 {
        shaped = mix(shaped, smoothstep(0.12 - edge, 0.12 + edge, shaped) * mix(0.6, 1.0, shaped), blocky);
    }
    return shaped*c.shape.y*0.004;
}
