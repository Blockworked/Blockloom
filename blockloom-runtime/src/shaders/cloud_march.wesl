import blockloom::blue_noise::blue_noise;
import blockloom::clouds::{CloudUniforms,styled_density,step_amount,step_cell,cell_exit};
import blockloom::sky::{SKY_UNIT,cube_lookup};
import blockloom::scattering::{dual_lobe_phase,beer,powder};
@group(0) @binding(0) var<uniform> c: CloudUniforms;
@if(!MULTISAMPLED) @group(0) @binding(1) var depth_tex: texture_depth_2d;
@if(MULTISAMPLED) @group(0) @binding(1) var depth_tex: texture_depth_multisampled_2d;
@group(0) @binding(2) var noise_tex: texture_3d<f32>;
@group(0) @binding(3) var repeat: sampler;
@group(0) @binding(4) var sky: texture_cube<f32>;
@group(0) @binding(5) var linear: sampler;
struct Output { @location(0) color: vec4<f32>, @location(1) depths: vec4<f32> }
fn world(uv:vec2<f32>,d:f32)->vec3<f32>{
    let p=c.world_from_clip*vec4<f32>(uv*vec2<f32>(2.0,-2.0)+vec2<f32>(-1.0,1.0),d,1.0);
    return p.xyz/p.w;
}
fn medium(p:vec3<f32>,footprint:f32,cone:f32)->f32 { return styled_density(p,c,noise_tex,repeat,footprint,cone); }
fn incident(p:vec3<f32>,ray:vec3<f32>,light:vec4<f32>,color:vec3<f32>,jitter:f32,sigma:f32,step:f32,h:f32,footprint:f32,cone:f32)->vec3<f32> {
    if max(max(color.x,color.y),color.z)<=0.0 {return vec3<f32>(0.0);}
    let direction=normalize(light.xyz);
    let light_step=(c.layer.y-c.layer.x)/f32(c.steps.y);
    var optical=0.0;
    if light.w>0.0 {
        for(var j=0u;j<c.steps.y;j++){optical+=medium(p+direction*(f32(j)+0.5+jitter*0.5)*light_step,footprint,cone)*light_step;}
    }
    let phase=dual_lobe_phase(dot(ray,direction),c.phase.x,c.phase.y,c.phase.z);
    let lit=exp(-optical)*(1.0+c.phase.w*powder(sigma,step))+c.lighting.z*exp(-optical*0.25)*h*0.15;
    return color*phase*lit;
}
@fragment fn fragment(@builtin(position) pixel:vec4<f32>)->Output {
    let full=min(vec2<i32>(pixel.xy)*2,vec2<i32>(c.screen.xy)-1);
    let uv=(vec2<f32>(full)+0.5)/c.screen.xy;
    let d=textureLoad(depth_tex,full,0);
    let ray=normalize(world(uv,0.00001)-c.camera.xyz);
    var scene_distance=200000.0;
    if d>0.0 { scene_distance=length(world(uv,d)-c.camera.xyz); }
    var out:Output; out.color=vec4<f32>(0.0); out.depths=vec4<f32>(0.0,scene_distance/1000.0,0.0,0.0);
    if abs(ray.y)<0.00001 { return out; }
    let a=(c.layer.x-c.camera.y)/ray.y; let b=(c.layer.y-c.camera.y)/ray.y;
    let start=max(min(a,b),0.0); let end=min(max(a,b),scene_distance);
    if end<=start || start>200000.0 { return out; }
    // Temporal reuse: with valid history, march one pixel of each 2x2 a
    // frame, visiting opposite corners first. The resolve fills the rest.
    if c.style.w>0.5 && c.previous_camera.w>0.0 {
        let phase=u32(c.camera.w)%4u;
        let mine=vec2<u32>((phase^(phase>>1u))&1u,phase&1u);
        if any(vec2<u32>(pixel.xy)%vec2<u32>(2u)!=mine) { out.depths.z=-1.0; return out; }
    }
    // Sparse weather needs fewer samples than a dense bank. Far rays cross a
    // slab thousands of metres long, so they get up to double the samples to
    // keep the step near what a pixel covers, and what is left over is
    // filtered out of the density rather than aliased.
    let spread=length(normalize(world(uv+vec2<f32>(2.0/c.screen.x,0.0),0.00001)-c.camera.xyz)-ray);
    let span=min(end,200000.0)-start;
    let base=max(8u,u32(f32(c.steps.x)*mix(0.5,1.0,clamp(c.shape.x*c.shape.y,0.0,1.0))));
    var count=clamp(u32(ceil(span/max(start*spread*4.0,300.0))),base,base*2u);
    // Stepped cells are near binary, so where the lattice is strong the march
    // walks it cell by cell and takes each cell once over its whole chord:
    // faces land on cell walls instead of between jittered samples. Near
    // cells come first; once the budget runs short, far cells merge.
    let lattice=step_amount(c,start*spread)>0.25;
    if lattice { count=base*8u; }
    let step=span/f32(count);
    let stop=start+span;
    let jitter=blue_noise(vec2<u32>(full),u32(c.camera.w));
    var trans=1.0; var rgb=vec3<f32>(0.0); var weighted=0.0; var weight=0.0;
    var t=start;
    for(var i=0u;i<count;i++) {
        out.depths.z+=1.0;
        var distance=start+(f32(i)+jitter)*step; var seg=step;
        var cone=distance*spread;
        if lattice {
            if t>=stop { break; }
            cone=t*spread;
            if step_amount(c,cone)>0.0 {
                // Merge corner clips, and never fall behind what finishing needs.
                let even=(stop-t)/f32(count-i);
                seg=min(max(cell_exit(c.camera.xyz+ray*t,ray,c,step_cell(c,cone)),even),stop-t);
                distance=t+seg*0.5;
            } else {
                // Past where the lattice fades, finish with even steps.
                seg=(stop-t)/f32(count-i);
                distance=t+seg*jitter;
            }
            t+=seg;
        }
        let p=c.camera.xyz+ray*distance;
        let footprint=max(seg,distance*spread);
        let sigma=medium(p,footprint,cone);
        if sigma>0.000001 {
            out.depths.w+=1.0;
            let h=clamp((p.y-c.layer.x)/(c.layer.y-c.layer.x),0.0,1.0);
            let ambient=textureSampleLevel(sky,linear,cube_lookup(normalize(vec3<f32>(ray.x,0.5+h,ray.z))),0.0).rgb*SKY_UNIT*c.lighting.x;
            let bounce=mix(1.0-c.lighting.y,1.0,h);
            let belly=mix(c.underside_tint.rgb,c.top_tint.rgb,h);
            let incoming=ambient*bounce*belly+incident(p,ray,c.sun,c.sun_color.rgb*c.top_tint.w,jitter,sigma,seg,h,footprint,cone)+incident(p,ray,c.moon,c.moon_color.rgb,jitter,sigma,seg,h,footprint,cone);
            let alpha=1.0-beer(sigma,seg); let w=trans*alpha;
            rgb+=incoming*w; weighted+=distance*w; weight+=w; trans*=1.0-alpha;
            if trans<c.layer.w { break; }
        }
    }
    out.color=vec4<f32>(rgb*c.lighting.w,1.0-trans);
    let distance=select((start+end)*0.5,weighted/max(weight,0.00001),weight>0.001);
    out.depths.x=distance/1000.0;
    return out;
}
