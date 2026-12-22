// WebGPU adapters for the desktop integrator. Distances are world metres.
import bevy_render::utils::octahedral_encode;
import bevy_pbr::render::rgb9e5::vec3_to_rgb9e5_;
import bevy_pbr::render::utils::{rand_f, rand_vec2f, sample_cosine_hemisphere};
import bevy_render::maths::{PI, orthonormalize};
import bevy_pbr::render::pbr_lighting::{D_GGX, V_SmithGGXCorrelated, specular_multiscatter, ggx_vndf_pdf};

const RAY_T_MIN = 0.001;
const RAY_T_MAX = 1e7;
const MIRROR_ROUGHNESS_THRESHOLD = 0.001;
const RAY_FLAG_NONE = 0u;
const RAY_QUERY_INTERSECTION_NONE = 0u;

struct ResolvedMaterial {
    base_color: vec3<f32>,
    metallic: f32,
    emissive: vec3<f32>,
    perceptual_roughness: f32,
    roughness: f32,
    reflectance: f32,
}

struct PathHit {
    material: ResolvedMaterial,
    world_position: vec3<f32>,
    world_normal: vec3<f32>,
    geometric_world_normal: vec3<f32>,
    area: f32,
    t: f32,
    kind: u32,
}

struct Sample {
    wi: vec3<f32>,
    throughput: vec3<f32>,
    pdf: f32,
}

struct LightSample {
    wi: vec3<f32>,
    radiance: vec3<f32>,
    inverse_pdf: f32,
    inverse_solid_angle_pdf: f32,
    brdf_rays_can_hit: bool,
}

fn material_at(h: Hit) -> ResolvedMaterial {
    return ResolvedMaterial(h.base.rgb, h.base.a, h.glow.rgb, h.glow.a, h.glow.a*h.glow.a, h.reflectance);
}

fn trace_ray(p: vec3<f32>, d: vec3<f32>, low: f32, high: f32, flags: u32) -> PathHit {
    let h = cast_ray(p, d, high, false);
    var result: PathHit;
    if h.distance >= high { return result; }
    return PathHit(material_at(h), p+d*h.distance, h.normal, h.face, h.area, h.distance, 1u);
}

fn resolve_ray_hit_full(h: PathHit) -> PathHit { return h; }

fn luminance(c: vec3<f32>) -> f32 { return dot(c, vec3(0.2126, 0.7152, 0.0722)); }

fn power_heuristic(a: f32, b: f32) -> f32 {
    if a <= 0.0 { return 0.0; }
    let ratio = b/a;
    return 1.0/(1.0+ratio*ratio);
}

fn sample_environment_map_light(d: vec3<f32>) -> vec3<f32> {
    if frame.map.w < 0.0 { return frame.flat.rgb; }
    let local = (frame.light_from_world * vec4(d, 0.0)).xyz;
    return textureSampleLevel(sky_map, sky_sampler, local * vec3(1.0,1.0,-1.0), 0.0).rgb * frame.map.w;
}

// The same split-sum fit as the denoiser.
fn F_AB(r: f32, nv: f32) -> vec2<f32> {
    let v = r*vec4(-1.0,-0.0275,-0.572,0.022) + vec4(1.0,0.0425,1.04,-0.04);
    return vec2(-1.04,1.04)*(min(v.x*v.x, exp2(-9.28*nv))*v.x+v.y)+v.zw;
}

fn lobe_energy(f0: vec3<f32>, ab: vec2<f32>) -> vec3<f32> {
    return (f0*ab.x + ab.y)*(1.0 + f0*(1.0/(ab.x+ab.y)-1.0));
}

fn dielectric(m: ResolvedMaterial) -> vec3<f32> {
    return vec3(0.16*m.reflectance*m.reflectance);
}

fn diffuse(m: ResolvedMaterial, ab: vec2<f32>) -> vec3<f32> {
    return m.base_color*(1.0-m.metallic)*(1.0-lobe_energy(dielectric(m),ab));
}

fn specular_probability(m: ResolvedMaterial, ab: vec2<f32>) -> f32 {
    let e = luminance(mix(lobe_energy(dielectric(m),ab), lobe_energy(m.base_color,ab), m.metallic));
    let p = e/max(e+luminance(diffuse(m,ab)),0.0001);
    return max(p,mix(0.5,p,m.perceptual_roughness));
}

fn fresnel(f: vec3<f32>, cosine: f32) -> vec3<f32> {
    return f + (1.0-f)*pow(saturate(1.0-cosine),5.0);
}

fn evaluate_brdf(v: vec3<f32>, l: vec3<f32>, n: vec3<f32>, m: ResolvedMaterial, ab: vec2<f32>) -> vec3<f32> {
    let nv = dot(v,n);
    let nl = dot(l,n);
    if min(nv,nl) < 0.0001 { return vec3(0.0); }
    let matte = diffuse(m,ab)*(nl/PI);
    if m.roughness <= MIRROR_ROUGHNESS_THRESHOLD { return matte; }
    let h = normalize(l+v);
    let d = D_GGX(m.roughness,saturate(dot(h,n)));
    let g = V_SmithGGXCorrelated(m.roughness,nv,nl);
    let a = dielectric(m);
    let b = m.base_color;
    let lh = dot(l,h);
    return matte + nl*mix(specular_multiscatter(d,g,fresnel(a,lh),a,ab,1.0),
        specular_multiscatter(d,g,fresnel(b,lh),b,ab,1.0),m.metallic);
}

fn brdf_pdf(v: vec3<f32>, l: vec3<f32>, n: vec3<f32>, m: ResolvedMaterial, ab: vec2<f32>) -> f32 {
    let p = specular_probability(m,ab);
    let matte = max(0.0,dot(l,n))/PI;
    if m.roughness <= MIRROR_ROUGHNESS_THRESHOLD { return (1.0-p)*matte; }
    let local = transpose(orthonormalize(n))*v;
    return mix(matte,ggx_vndf_pdf(local,saturate(dot(n,normalize(v+l))),m.roughness),p);
}

// Sample a bounded spherical cap in the stretched GGX frame.
fn glossy(v: vec3<f32>, n: vec3<f32>, alpha: f32, u: vec2<f32>) -> vec3<f32> {
    let basis = orthonormalize(n);
    let i = transpose(basis)*v;
    let stretch = vec3(alpha,alpha,1.0);
    let axis = normalize(i*stretch);
    let s = 1.0+length(i.xy);
    let zmax = axis.z*(1.0-alpha*alpha)/(1.0+pow(alpha*i.z/s,2.0));
    let z = mix(1.0,-zmax,u.y);
    let phi = u.x*2.0*PI;
    let cap = vec3(vec2(cos(phi),sin(phi))*sqrt(saturate(1.0-z*z)),z);
    return reflect(-v,basis*normalize((axis+cap)*stretch));
}

fn evaluate_and_sample_brdf(v: vec3<f32>, n: vec3<f32>, m: ResolvedMaterial, ab: vec2<f32>, rng: ptr<function,u32>) -> Sample {
    var empty: Sample;
    let nv = dot(n,v);
    if nv < 0.0001 { return empty; }
    let p = specular_probability(m,ab);
    var l: vec3<f32>;
    if rand_f(rng) < 1.0-p {
        l = sample_cosine_hemisphere(n,rng);
    } else if m.roughness <= MIRROR_ROUGHNESS_THRESHOLD {
        let f0 = mix(dielectric(m),m.base_color,m.metallic);
        return Sample(reflect(-v,n),fresnel(f0,nv)/p,1e20);
    } else {
        l = glossy(v,n,m.roughness,rand_vec2f(rng));
    }
    if dot(n,l) <= 0.0 { return empty; }
    let pdf = brdf_pdf(v,l,n,m,ab);
    if pdf <= 0.0 { return empty; }
    return Sample(l,evaluate_brdf(v,l,n,m,ab)/pdf,pdf);
}

fn random_emissive_light_pdf(hit: PathHit, distance: f32, cosine: f32) -> f32 {
    if hit.area <= 0.0 { return 0.0; }
    // map.y is the reciprocal probability of selecting this triangle.
    return distance*distance/(frame.map.y*hit.area*cosine);
}

fn sample_random_light(p: vec3<f32>, n: vec3<f32>, rng: ptr<function,u32>) -> LightSample {
    var light: LightSample;
    var reach = RAY_T_MAX;
    let pick = rand_f(rng);
    if pick < frame.map.x {
        light.wi = frame.sun.xyz;
        light.radiance = frame.direct.rgb;
        light.inverse_pdf = 1.0/frame.map.x;
    } else if frame.map.z > 0.0 {
        let index = u32(objects[0].w)+4u*min(u32(rand_f(rng)*frame.map.z),u32(frame.map.z)-1u);
        let a = objects[index];
        let b = objects[index+1u];
        let c = objects[index+2u];
        var uv = rand_vec2f(rng);
        if uv.x+uv.y > 1.0 { uv = 1.0-uv; }
        let delta = a.xyz + b.xyz*uv.x + c.xyz*uv.y - p;
        let d2 = dot(delta,delta);
        if d2 < 1e-6 { return light; }
        let area_vector = 0.5*cross(b.xyz,c.xyz);
        light.wi = delta*inverseSqrt(d2);
        let projected = dot(area_vector,-light.wi);
        if projected <= a.w*length(area_vector) { return light; }
        reach = sqrt(d2)-RAY_T_MIN;
        light.radiance = objects[index+3u].rgb;
        light.inverse_pdf = projected*frame.map.y/d2;
        light.inverse_solid_angle_pdf = light.inverse_pdf;
        light.brdf_rays_can_hit = true;
    } else { return light; }
    if dot(light.wi,n) <= 0.0 || cast_ray(p,light.wi,reach,true).distance < reach {
        light.radiance = vec3(0.0);
    }
    return light;
}

struct PathOutput {
    @location(0) color: vec4<f32>,
    @location(1) guide: vec4<u32>,
    @location(2) motion: vec4<f32>,
}

@fragment
fn path_fragment(@builtin(position) pos: vec4<f32>) -> PathOutput {
    let pixel = vec2<u32>(pos.xy);
    let z = textureLoad(depth,pixel,0);
    let original = PathOutput(textureLoad(screen,pixel,0),vec4(0u),vec4(0.0));
    if z <= 0.0 { return original; }
    let uv = pos.xy/frame.size.xy;
    let h = frame.world_from_clip*vec4(uv.x*2.0-1.0,1.0-uv.y*2.0,z,1.0);
    let point = h.xyz/h.w;
    let v = normalize(frame.camera.xyz-point);
    let radius = max(0.003,0.0001*distance(point,frame.camera.xyz));
    let first = cast_ray(point+v*radius,-v,2.0*radius,false);
    if first.distance >= 2.0*radius { return original; }
    let m = material_at(first);
    let n = first.normal;
    var rng = pixel.x + pixel.y*u32(frame.size.x) + frame.counts.z*5782582u;
    var sum = vec3(0.0);
    for (var i=0u; i<frame.counts.x; i++) {
        let path = trace_path(point,n,v,m,frame.counts.y,&rng);
        let exp = bitcast<vec3<u32>>(path)&vec3(0x7f800000u);
        if all(exp != vec3(0x7f800000u)) { sum += path; }
    }
    let lit = (sum/f32(frame.counts.x)+m.emissive)*frame.size.z;
    let oct = vec2<u32>(round(octahedral_encode(n)*4095.0));
    let guide = vec4(pack4x8unorm(vec4(pow(max(m.base_color,vec3(0.0)),vec3(1.0/2.2)),m.perceptual_roughness)),
        vec3_to_rgb9e5_(m.emissive),pack4x8unorm(vec4(m.reflectance,m.metallic,0.0,0.0)),max(1u,oct.x|(oct.y<<12u)));
    // Reproject the same material point without adding a motion prepass texture to PBR.
    let previous = vec4(first.previous,1.0);
    let clip = frame.previous_clip*previous;
    let prev_uv = (clip.xy/max(clip.w,0.0001))*vec2(0.5,-0.5)+0.5;
    let motion = vec4(uv-prev_uv,dot(frame.previous_depth,previous),0.0);
    return PathOutput(vec4(lit,1.0),guide,motion);
}
