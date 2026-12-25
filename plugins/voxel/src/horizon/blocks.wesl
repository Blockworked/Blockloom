import bevy_pbr::render::{
    mesh_functions::{get_world_from_local, get_previous_world_from_local, mesh_position_local_to_world, get_tag},
    view_transformations::position_world_to_clip,
};
@if(PREPASS_PIPELINE)
import bevy_pbr::prepass::io::VertexOutput;
@else
import bevy_pbr::render::forward_io::VertexOutput;

import bevy_pbr::render::pbr_functions::visibility_range_dither;
@if(!PREPASS_PIPELINE || DEFERRED_PREPASS)
import bevy_pbr::render::mesh_view_bindings::{globals, view as camera};
@if(PREPASS_PIPELINE && PREPASS_FRAGMENT)
import bevy_pbr::prepass::io::FragmentOutput;
@if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS)
import bevy_pbr::{prepass::bindings as prepass_bindings, render::mesh_view_bindings::view};
@if(DEFERRED_PREPASS)
import bevy_pbr::deferred::functions::deferred_output;
@if(!PREPASS_PIPELINE || DEFERRED_PREPASS)
import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
};
@if(!PREPASS_PIPELINE)
import bevy_pbr::render::{
    forward_io::FragmentOutput,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var tiles: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var repeat_tiles: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> colors: array<vec4<f32>, 64>;

@group(constants::MATERIAL_BIND_GROUP) @binding(103) var<uniform> grid: vec4<i32>;

@group(constants::MATERIAL_BIND_GROUP) @binding(104) var<uniform> texels: f32;

struct Corner {
    @builtin(instance_index) instance: u32,
    @location(0) data: u32,
}

// Only the position and the water depth vary over a face. A small vertex is
// what keeps millions of distant corners cheap.
struct Slim {
    @builtin(position) position: vec4<f32>,
    @location(0) at: vec4<f32>,
    // Face 3 bits, style 6, slot 6, dither 6.
    @location(1) @interpolate(flat) code: u32,
    @if(!PREPASS_PIPELINE || DEFERRED_PREPASS)
    @location(2) @interpolate(flat) instance: u32,
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS)
    @location(3) previous: vec4<f32>,
    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION)
    @location(4) unclipped_depth: f32,
}

struct Face {
    face: u32,
    style: u32,
    slot: u32,
    mode: u32,
    dither: i32,
    normal: vec3<f32>,
}

fn face_normal(face: u32) -> vec3<f32> {
    var normal = vec3<f32>(0.0);
    normal[face >> 1u] = select(-1.0, 1.0, (face & 1u) == 1u);
    return normal;
}

fn unpack(code: u32) -> Face {
    let slot = (code >> 9u) & 63u;
    let face = code & 7u;
    return Face(face, (code >> 3u) & 63u, slot, u32(round(colors[slot].w)),
        i32((code >> 15u) & 63u) - 16, face_normal(face));
}

@vertex
fn vertex(input: Corner) -> Slim {
    let pos = input.data & 4194303u;
    let tag = (input.data >> 22u) & 7u;
    // Slot zero is free on a visible face. It stores the shallowest stream level.
    let raw = (input.data >> 25u) & 31u;
    let special = tag >= 6u;
    let key = (tag & 1u) * 32u + raw;
    let face = select(tag, key % 6u, special);
    let style = select(0u, 33u + key / 6u, special);
    let plant = style == 39u || style == 40u;
    let id = select(select(raw, 32u, raw == 0u), select(6u, 1u, style == 41u), special);
    let material = select(min(id, 28u), 28u, style == 42u);
    let shade = input.data >> 30u;
    let water = select(0.0, (f32(id) - 27.0) / 6.0, id >= 28u && shade != 3u);
    var p = vec4<f32>(f32(pos % 129u), f32(pos / 129u % 129u) - water, f32(pos / 16641u), 1.0);
    if plant { p = vec4<f32>(p.xyz - face_normal(face) * 0.5, 1.0); }
    let world = mesh_position_local_to_world(get_world_from_local(input.instance), p);
    let grass = material == 3u || material == 15u || material == 16u;
    let slot = select(material + select(32u, 0u, face == 3u), 2u, grass && face == 2u);
    var out: Slim;
    out.position = position_world_to_clip(world.xyz);
    out.at = vec4<f32>(world.xyz, f32(shade));
    out.code = face | (style << 3u) | (slot << 9u) | (min(get_tag(input.instance), 32u) << 15u);
    @if(!PREPASS_PIPELINE || DEFERRED_PREPASS) { out.instance = input.instance; }
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) {
        out.previous = mesh_position_local_to_world(get_previous_world_from_local(input.instance), p);
    }
    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) {
        out.unclipped_depth = out.position.z;
        out.position.z = min(out.position.z, 1.0);
    }
    return out;
}

@if(!PREPASS_PIPELINE || DEFERRED_PREPASS)
fn face_color(f: Face, shade: f32) -> vec4<f32> {
    if f.style == 39u || f.style == 40u { return vec4<f32>(1.0); }
    // Reduce skylight on walls and in the pockets between steps.
    let sky = select(select(0.83, 0.69, f.face < 2u), 1.0, f.face == 3u);
    let ao = select(1.0 - 0.15 * shade, 1.0, (f.slot & 31u) == 28u);
    var tint = colors[f.slot].rgb;
    switch f.style {
        case 33u: { tint=vec3<f32>(1.08,0.285,0.026); }
        case 34u: { tint=vec3<f32>(0.092,0.453,0.046); }
        case 35u: { tint=vec3<f32>(0.22,0.32,0.075); }
        case 36u: { tint=vec3<f32>(0.084,0.30,0.149); }
        case 37u: { tint=vec3<f32>(0.072,0.231,0.113); }
        case 38u: { tint=vec3<f32>(0.48,0.66,0.145); }
        case 41u: { tint*=vec3<f32>(0.51,0.55,0.64); }
        default: {}
    }
    return vec4<f32>(tint * sky * ao, 1.0);
}

// The full vertex Bevy's lighting expects, rebuilt for one pixel.
@if(!PREPASS_PIPELINE || DEFERRED_PREPASS)
fn expand(input: Slim, f: Face) -> VertexOutput {
    var out: VertexOutput;
    out.position = input.position;
    out.world_position = vec4<f32>(input.at.xyz, 1.0);
    @if(!PREPASS_PIPELINE || NORMAL_PREPASS_OR_DEFERRED_PREPASS) { out.world_normal = f.normal; }
    @if(VERTEX_UVS_A) { out.uv = vec2<f32>(f32(f.face), input.at.w); }
    @if(VERTEX_UVS_B) { out.uv_b = vec2<f32>(f32(f.slot), f32(f.mode + f.style * 8u)); }
    @if(VERTEX_COLORS) { out.color = face_color(f, input.at.w); }
    @if(VERTEX_OUTPUT_INSTANCE_INDEX) { out.instance_index = input.instance; }
    @if(VISIBILITY_RANGE_DITHER) { out.visibility_range_dither = f.dither; }
    @if(PREPASS_PIPELINE && MOTION_VECTOR_PREPASS) { out.previous_world_position = input.previous; }
    @if(PREPASS_PIPELINE && UNCLIPPED_DEPTH_ORTHO_EMULATION) { out.unclipped_depth = input.unclipped_depth; }
    return out;
}

// Depth, shadow and color must see precisely the same rotated holes.
fn texel(input: Slim, f: Face) -> vec4<f32> {
    let face = f.face;
    let normal = f.normal;
    let p = input.at.xyz;
    let n = abs(normal);
    let wall = select(p.xy, p.zy, n.x > 0.5) * vec2<f32>(1.0, -1.0);
    let uv = select(wall, p.zx, n.y > 0.5);
    let layer = i32(f.slot);
    let style = f.style;
    let leaf = (layer & 31) == 6;
    let width = select(1.0, 0.68, leaf);
    let dx = dpdx(uv) * width;
    let dy = dpdy(uv) * width;
    @if(PREPASS_PIPELINE && !DEFERRED_PREPASS) {
        if (f.mode & 4u) == 0u && style != 39u && style != 40u { return vec4<f32>(1.0); }
    }
    if style == 39u || style == 40u {
        let ij = vec2<i32>(floor(fract(uv)*16.0));
        let x=ij.x-8;
        let y=15-ij.y;
        let hue=i32(round(input.at.w));
        let stem = vec4<f32>(0.088,0.384,0.032,1.0);
        if style == 40u {
            if (x==0 && y<15) || (x==3 && y<11) || (x== -3 && y<9) || (abs(x)==1+y/3 && y<9) {
                return select(stem,vec4<f32>(0.52,0.29,0.086,1.0),y>10);
            }
        } else {
            let h=8+hue;
            let d=abs(y-h);
            if abs(x)+d<=4 && abs(x)<=3 && d<=3 {
                if abs(x)+d<2 {return vec4<f32>(1.0,0.62,0.045,1.0);}
                let petals=array<vec3<f32>,4>(vec3<f32>(0.99,0.15,0.32),vec3<f32>(1.0,0.71,0.045),vec3<f32>(1.0,0.94,0.86),vec3<f32>(0.43,0.22,0.98));
                return vec4<f32>(petals[hue],1.0);
            }
            if y<h && (x==0 || (y<5 && abs(x)==y-1)) {return stem;}
        }
        return vec4<f32>(0.0);
    }
    // Sample the solid side of the plane. Preserve gradients across adjacent turns.
    let cell = vec3<u32>(vec3<i32>(floor(p - normal * 0.25)) - grid.xyz);
    var h = bitcast<u32>(grid.w) ^ (cell.x * 0x8da6b343u) ^ (cell.y * 0xd8163841u) ^ (cell.z * 0xcb1ab31fu);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h ^= h >> 15u;
    let mode = f.mode & 3u;
    // Grass bottoms share the dirt layer with dirt tops. Only +Y may turn.
    let turn = select(0u, h & 3u, face == 3u && mode == 1u);
    var oriented = select(uv, vec2<f32>(-uv.y, uv.x), (turn & 1u) != 0u);
    oriented = select(oriented, -oriented, (turn & 2u) != 0u);
    var tile = textureSampleGrad(tiles, repeat_tiles, oriented, layer, dx, dy);
    @if(!PREPASS_PIPELINE || DEFERRED_PREPASS) {
        if leaf {
            // Keep clusters of dark interior leaves as the holes become subpixel.
            let variation = f32((h >> 6u) & 255u) * (0.38 / 255.0);
            if style == 33u {
                let gold = fract(sin(dot(floor(p.xz*0.167),vec2<f32>(7.3,24.1)))*941.5);
                tile = vec4<f32>(tile.rgb*vec3<f32>(1.0,0.37+gold*1.86,0.85),tile.a);
            }
            let cover = smoothstep(0.42, 0.95, tile.a);
            tile = vec4<f32>(tile.rgb * (0.47 + variation + 0.46 * cover), tile.a);
        } else if (layer & 31) == 1 {
            // Retain stone detail after the individual texels disappear.
            tile = vec4<f32>(tile.rgb * (0.86 + f32((h >> 6u) & 255u) * (0.25 / 255.0)), tile.a);
        }
    }
    return tile;
}

// Snap tangential lighting coordinates only. A plane stays on its own side of a wall.
fn light_position(p: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    if texels <= 0.0 { return p; }
    let center = (floor(p * texels) + 0.5) / texels;
    return select(center, p, abs(normal) > vec3<f32>(0.5));
}

@if(!PREPASS_PIPELINE || DEFERRED_PREPASS)
fn river(p: vec3<f32>, depth: f32) -> vec3<f32> {
    let eye = camera.world_position - p;
    let dist = max(0.01, length(eye));
    let grazing = 1.0 - abs(eye.y / dist);
    let t = globals.time;
    let q = floor(p.xz * 16.0) / 16.0;
    let a = sin(dot(q, vec2<f32>(1.27, 4.1)) + 1.6 * t);
    let b = sin(dot(q, vec2<f32>(-0.67, 7.2)) - 1.22 * t + a);
    let c = sin(dot(q, vec2<f32>(3.8, 0.6)) + t + b);
    let ripple = (a + b + c) * (1.0 - smoothstep(24.0, 100.0, dist));
    let shallows = vec3<f32>(0.042, 0.263, 0.259);
    let channel = vec3<f32>(0.014, 0.126, 0.199);
    let deep = vec3<f32>(0.009, 0.066, 0.133);
    let bed = mix(mix(shallows, channel, clamp(depth, 0.0, 1.0)), deep, clamp(depth - 1.0, 0.0, 1.0));
    let sky = vec3<f32>(0.26, 0.46, 0.61);
    let fresnel = grazing * grazing * (0.44 + 0.066 * ripple);
    return mix(bed, sky, fresnel) * (1.0 + 0.066 * ripple) + sky * 0.32 * smoothstep(2.0, 2.7, ripple);
}

@if(PREPASS_PIPELINE && !PREPASS_FRAGMENT)
@fragment
fn fragment(input: Slim) {
    let face = unpack(input.code);
    let tile = texel(input, face);
    visibility_range_dither(input.position, face.dither);
    if tile.a < 0.5 { discard; }
}

@if(!PREPASS_PIPELINE || PREPASS_FRAGMENT)
@fragment
fn fragment(input: Slim, @builtin(front_facing) front: bool) -> FragmentOutput {
    let face = unpack(input.code);
    let tile = texel(input, face);
    visibility_range_dither(input.position, face.dither);
    var result: FragmentOutput;
    @if(PREPASS_PIPELINE && !DEFERRED_PREPASS) {
        if tile.a < 0.5 { discard; }
        @if(NORMAL_PREPASS) {
            result.normal = vec4<f32>(face.normal * 0.5 + vec3<f32>(0.5), 1.0);
        }
        @if(UNCLIPPED_DEPTH_ORTHO_EMULATION) {
            result.frag_depth = input.unclipped_depth;
        }
        @if(MOTION_VECTOR_PREPASS) {
            let now = view.unjittered_clip_from_world * vec4<f32>(input.at.xyz, 1.0);
            let then = prepass_bindings::previous_view_uniforms.unjittered_clip_from_world * input.previous;
            result.motion_vector = (now.xy / now.w - then.xy / then.w) * vec2<f32>(0.5, -0.5);
        }
    }
    @if(!PREPASS_PIPELINE || DEFERRED_PREPASS) {
        let p = light_position(input.at.xyz, face.normal);
        let full = expand(input, face);
        // The view vector and shadow lookup must use the same texel centre.
        var lit = full;
        lit.world_position = vec4<f32>(p, 1.0);
        var surface = pbr_input_from_standard_material(lit, front);
        let id = face.slot & 31u;
        surface.material.base_color *= tile;
        if id == 28u {
            var water_color=river(p, input.at.w);
            if face.style==42u && abs(face.normal.y)<0.5 {
                let fall=floor(p*8.0)*0.125;
                let across=dot(fall.xz,vec2<f32>(2.71,3.13));
                let ribbon=sin(across+sin(across*3.14)+0.23*sin(fall.y*0.8+globals.time*6.8));
                let foam=sin(fall.y*1.4+globals.time*12.0+across*4.67+ribbon*2.0);
                water_color=mix(vec3<f32>(0.032,0.253,0.346),vec3<f32>(0.69,0.92,0.99),0.29+0.18*ribbon+0.12*foam);
            }
            surface.material.base_color = vec4<f32>(water_color, 1.0);
        } else if id == 7u {
            surface.material.emissive = vec4<f32>(tile.rgb * 230.0, 1.0);
        }
        surface.material.base_color = alpha_discard(surface.material.flags, surface.material.alpha_cutoff, surface.material.base_color);
        @if(DEFERRED_PREPASS) {
            result = deferred_output(full, surface);
        }
        @if(!PREPASS_PIPELINE) {
            result.color = main_pass_post_lighting_processing(surface, apply_pbr_lighting(surface));
        }
    }
    return result;
}
