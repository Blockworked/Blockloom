// Forward shading supplies primary visibility. All secondary visibility is in world space.
struct Frame {
    world_from_clip: mat4x4<f32>,
    camera: vec4<f32>,
    sun: vec4<f32>,
    sunlight: vec4<f32>,
    ambient: vec4<f32>,
    sky: vec4<f32>,
    grid: vec4<f32>,
    size: vec4<f32>,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var screen: texture_2d<f32>;
@if(MULTISAMPLED)
@group(0) @binding(2) var depth: texture_depth_multisampled_2d;
@if(!MULTISAMPLED)
@group(0) @binding(2) var depth: texture_depth_2d;
@group(0) @binding(3) var<storage,read> objects: array<vec4<f32>>;
@group(0) @binding(4) var<storage,read> mesh: array<vec4<f32>>;

@group(0) @binding(5) var<storage,read> cells: array<u32>;

struct Hit {
    normal: vec3<f32>,
    distance: f32,
    base: vec4<f32>,
    glow: vec4<f32>,
}

fn reciprocal(d:vec3<f32>)->vec3<f32>{
    return 1.0/select(d,vec3<f32>(1e-12),abs(d)<vec3<f32>(1e-12));
}

fn intersects(lo:vec3<f32>, hi:vec3<f32>, p:vec3<f32>, inv:vec3<f32>, limit:f32)->bool {
    let a=(lo-p)*inv;
    let b=(hi-p)*inv;
    let near=min(a,b);
    let far=max(a,b);
    return max(max(near.x,near.y),max(near.z,0.0001))<=min(min(far.x,far.y),min(far.z,limit));
}

// Amanatides-Woo traversal of the plugin's local volume, including off-camera cells.
fn trace_grid(start:vec3<f32>, dir:vec3<f32>, limit:f32)->Hit {
    var hit=Hit(vec3<f32>(0.0),limit,vec4<f32>(0.0),vec4<f32>(0.0));
    let size=i32(frame.grid.w);
    if size==0 {return hit;}
    let origin=start-frame.grid.xyz;
    let inv=reciprocal(dir);
    let near=min(-origin*inv,(vec3<f32>(frame.grid.w)-origin)*inv);
    var t=max(0.0,max(near.x,max(near.y,near.z)));
    var cell=vec3<i32>(floor(origin+dir*(t+0.0001)));
    let delta=select(vec3<i32>(-1),vec3<i32>(1),dir>=vec3<f32>(0.0));
    var times=(vec3<f32>(cell+max(delta,vec3<i32>(0)))-origin)*inv;
    var normal=-dir;
    for(var step=0;step<96;step++){
        if t>=limit || any(cell<vec3<i32>(0)) || any(cell>=vec3<i32>(size)){break;}
        let value=cells[cell.x+size*(cell.y+size*cell.z)];
        if value!=0u && t>0.0001 {
            let color=unpack4x8unorm(value).rgb;
            let emission=f32((value>>24u)-1u)/16.0;
            return Hit(normal,t,vec4<f32>(color,0.0),vec4<f32>(color*emission,0.9));
        }
        var axis=select(1u,0u,times.x<times.y);
        if times.z<times[axis]{axis=2u;}
        t=times[axis];
        times[axis]+=abs(inv[axis]);
        cell[axis]+=delta[axis];
        normal=vec3<f32>(0.0);
        normal[axis]=-f32(delta[axis]);
    }
    return hit;
}

fn cast_ray(start:vec3<f32>, dir:vec3<f32>, limit:f32, shadow:bool)->Hit {
    var hit=trace_grid(start,dir,limit);
    if shadow && hit.distance<limit {return hit;}
    let inv=reciprocal(dir);
    var node=0u;
    let end=u32(objects[0].w);
    var work=0u;
    while node<end && work<320u {
        work++;
        let low=objects[node];
        let high=objects[node+1u];
        if !intersects(low.xyz,high.xyz,start,inv,hit.distance) {
            node+=u32(low.w);
            continue;
        }
        node+=2u;
        if high.w==0.0 {continue;}
        let slot=node;
        node+=6u;
        let a=objects[slot];
        let b=objects[slot+1u];
        let c=objects[slot+2u];
        let normal_matrix=mat3x3<f32>(a.xyz,b.xyz,c.xyz);
        let origin=transpose(normal_matrix)*start+vec3<f32>(a.w,b.w,c.w);
        let direction=transpose(normal_matrix)*dir;
        let local_inv=reciprocal(direction);
        var i=u32(objects[slot+5u].x);
        let last=i+u32(mesh[i].w);
        while i<last && work<320u {
            work++;
            let lo=mesh[i];
            let hi=mesh[i+1u];
            if !intersects(lo.xyz,hi.xyz,origin,local_inv,hit.distance) {
                i+=u32(lo.w);
                continue;
            }
            i+=2u;
            for (var j=0u;j<u32(hi.w);j++) {
                let v=mesh[i];
                let e=mesh[i+1u];
                let f=mesh[i+2u];
                i+=6u;
                let p=cross(direction,f.xyz);
                let det=dot(e.xyz,p);
                if abs(det)<1e-10 {continue;}
                let s=origin-v.xyz;
                let u=dot(s,p)/det;
                if u<0.0 || u>1.0 {continue;}
                let q=cross(s,e.xyz);
                let w=dot(direction,q)/det;
                if w<0.0 || u+w>1.0 {continue;}
                let t=dot(f.xyz,q)/det;
                if t<=0.0001 || t>=hit.distance {continue;}
                hit.distance=t;
                if shadow {return hit;}
                let n=mesh[i-3u].xyz*(1.0-u-w)+mesh[i-2u].xyz*u+mesh[i-1u].xyz*w;
                let normal=normalize(normal_matrix*n);
                hit.normal=select(normal,-normal,dot(normal,dir)>0.0);
                hit.base=objects[slot+3u]*vec4<f32>(v.w,e.w,f.w,1.0);
                hit.glow=objects[slot+4u];
            }
        }
    }
    return hit;
}

@fragment
fn fragment(@builtin(position) pos:vec4<f32>)->@location(0) vec4<f32>{
    let pixel=vec2<i32>(pos.xy);
    let scene=textureLoad(screen,pixel,0);
    let z=textureLoad(depth,pixel,0);
    let uv=pos.xy/frame.size.xy;
    let homogeneous=frame.world_from_clip*vec4<f32>(uv.x*2.0-1.0,1.0-uv.y*2.0,max(z,1e-7),1.0);
    let point=homogeneous.xyz/homogeneous.w;
    let view=normalize(point-frame.camera.xyz);
    let face=cross(dpdy(point),dpdx(point));
    if z<=0.0 || length(point-frame.camera.xyz)>frame.camera.w {return scene;}
    // Match the rasterized surface to its smooth normal and material.
    let primary=cast_ray(point-view*0.03,view,0.06,false);
    var normal=primary.normal;
    if primary.distance>=0.06 {
        if dot(face,face)<1e-15 {return scene;}
        normal=normalize(select(face,-face,dot(face,view)>0.0));
    }
    let distance=frame.camera.w;
    let bias=max(0.002,0.0003*length(point-frame.camera.xyz));
    var origin=point+normal*bias;
    let cos_theta=clamp(dot(-view,normal),0.0,1.0);
    let gloss=1.0-primary.glow.w;
    let spec=mix(vec3<f32>(0.04),primary.base.rgb,primary.base.a);
    var weight=mix(spec,vec3<f32>(1.0),pow(1.0-cos_theta,5.0))*gloss*gloss;
    var ray=reflect(view,normal);
    var color=scene.rgb*(vec3<f32>(1.0)-weight);
    if max(max(weight.r,weight.g),weight.b)<0.025 {
        if frame.sky.w<2.0 {return scene;}
        // Integrate diffuse light over a small fixed hemisphere, with distance falloff.
        let tangent=normalize(cross(normal,select(vec3<f32>(0.0,1.0,0.0),vec3<f32>(1.0,0.0,0.0),abs(normal.y)>0.9)));
        let bitangent=cross(normal,tangent);
        var irradiance=vec3<f32>(0.0);
        let samples=min(3u,u32(frame.sky.w)-1u);
        for(var i=0u;i<samples;i++){
            let angle=6.2831853*f32(i)/f32(samples);
            ray=normalize(normal+tangent*cos(angle)+bitangent*sin(angle));
            let reach=min(distance,5.0);
            let h=cast_ray(origin,ray,reach,false);
            if h.distance<reach {
                let falloff=1.0-h.distance/reach;
                let light=frame.ambient.rgb+max(dot(h.normal,frame.sun.xyz),0.0)*frame.sunlight.rgb;
                irradiance+=falloff*(h.glow.rgb+h.base.rgb*light-vec3<f32>(0.6));
            }
        }
        color=scene.rgb+min(scene.rgb,vec3<f32>(1.0))*clamp(irradiance/f32(samples),vec3<f32>(-0.5),vec3<f32>(2.0))*0.42;
    } else {
        for(var bounce=0u;bounce<u32(frame.sun.w);bounce++){
            let h=cast_ray(origin,ray,distance,false);
            if h.distance>=distance { color+=weight*frame.sky.rgb; break; }
            origin+=ray*h.distance+h.normal*bias;
            var shade=max(dot(h.normal,frame.sun.xyz),0.0);
            if shade>0.0 && cast_ray(origin,frame.sun.xyz,distance,true).distance<distance {shade=0.0;}
            color+=weight*(h.glow.xyz+h.base.rgb*(min(frame.ambient.rgb,vec3<f32>(0.34))+shade*frame.sunlight.rgb));
            if h.base.a<0.55 || h.glow.w>0.55 {break;}
            weight*=h.base.rgb*h.base.a;
            ray=reflect(ray,h.normal);
        }
    }
    return vec4<f32>(color,scene.a);
}
