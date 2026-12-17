// Pen and ink over a lit surface (study 032). The stroke math is
// `blockloom_core::ink::coverage`, line for line: keep the two in step.
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};
import bevy_pbr::render::mesh_view_bindings::view;

struct InkUniforms {
    ink: vec4<f32>,
    paper: vec4<f32>,
    // Pen width in pixels, stroke gap in pixels, strokes per UV unit, wobble.
    stroke: vec4<f32>,
    // Tone thresholds, lightest first; unused layers are -1.
    tones: vec4<f32>,
    // Hatch angle of each layer, radians.
    angles: vec4<f32>,
    // Mode (0 anchored, 1 plain, 2 screen), layers, fade distance, regions.
    options: vec4<f32>,
    // UV rectangles left in the surface's own look: min u, min v, max u, max v.
    regions: array<vec4<f32>, 4>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> ink: InkUniforms;

const MAX_LEVEL: f32 = 8.0;
const BAND: f32 = 0.1;

fn turn(v: vec2<f32>, angle: f32) -> vec2<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return vec2<f32>(v.x * c - v.y * s, v.x * s + v.y * c);
}

// Ink on a line set: lines at integer `x`, `per_px` lines a pixel.
fn ink_line(x: f32, per_px: f32, width: f32) -> f32 {
    let d = abs(x - round(x));
    return clamp(0.5 * width + 0.5 - d / max(per_px, 1e-6), 0.0, 1.0);
}

fn hatch(uv: vec2<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>, screen: vec2<f32>, angle: f32, phase: f32) -> f32 {
    let width = ink.stroke.x;
    let gap = ink.stroke.y;
    let density = ink.stroke.z;
    let mode = ink.options.x;
    if mode > 1.5 {
        let x = turn(screen, -angle).x / gap + phase;
        return ink_line(x, 1.0 / gap, width);
    }
    let u = turn(uv, -angle);
    let wobble = ink.stroke.w * 0.25 * sin(u.y * density * 0.37);
    let x0 = u.x * density + wobble + phase;
    let gx = turn(duv_dx, -angle).x * density;
    let gy = turn(duv_dy, -angle).x * density;
    let per_px = sqrt(gx * gx + gy * gy);
    if mode > 0.5 {
        let d = abs(x0 - round(x0));
        let half = 0.08 * width;
        return clamp(0.5 + (half - d) / max(per_px, 1e-6), 0.0, 1.0);
    }
    let j = clamp(log2(1.0 / (gap * max(per_px, 1e-9))), 0.0, MAX_LEVEL);
    let lo = floor(j);
    let scale = exp2(lo);
    let x = x0 * scale;
    let per = per_px * scale;
    let kept = ink_line(x, per, width);
    // The next level's strokes fall halfway between this level's.
    let fade = smoothstep(0.5 - BAND, 0.5 + BAND, j - lo);
    let added = ink_line(x + 0.5, per, width) * fade;
    return max(kept, added);
}

fn coverage(uv: vec2<f32>, duv_dx: vec2<f32>, duv_dy: vec2<f32>, screen: vec2<f32>, tone: f32, distance: f32) -> f32 {
    var paper = 1.0;
    let layers = i32(ink.options.y);
    for (var k = 0; k < 4; k += 1) {
        if k >= layers {
            break;
        }
        let threshold = ink.tones[k];
        let dark = smoothstep(threshold + 0.05, threshold - 0.05, tone);
        if dark <= 0.0 {
            continue;
        }
        let phase = 0.37 * f32(k);
        paper *= 1.0 - hatch(uv, duv_dx, duv_dy, screen, ink.angles[k], phase) * dark;
    }
    var covered = 1.0 - paper;
    let fade = ink.options.z;
    if fade > 0.0 {
        covered *= 1.0 - smoothstep(fade, fade * 1.5, distance);
    }
    return covered;
}

fn skipped(uv: vec2<f32>) -> bool {
    let count = i32(ink.options.w);
    for (var i = 0; i < 4; i += 1) {
        if i >= count {
            break;
        }
        let r = ink.regions[i];
        if all(uv >= r.xy) && all(uv <= r.zw) {
            return true;
        }
    }
    return false;
}

fn luminance(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let pbr = pbr_input_from_standard_material(in, is_front);
    // Derivatives first, while every pixel of the quad runs the same path.
    var uv = vec2<f32>(0.0);
    var duv_dx = vec2<f32>(0.0);
    var duv_dy = vec2<f32>(0.0);
    var anchored = false;
    @if(VERTEX_UVS_A) {
        uv = in.uv;
        duv_dx = dpdx(in.uv);
        duv_dy = dpdy(in.uv);
        anchored = true;
    }
    var out: FragmentOutput;
    let lit = apply_pbr_lighting(pbr);
    if anchored && skipped(uv) {
        out.color = main_pass_post_lighting_processing(pbr, lit);
        return out;
    }
    // Tone is the light on a white surface, darkened by the surface's own colour.
    var white = pbr;
    white.material.base_color = vec4<f32>(1.0, 1.0, 1.0, pbr.material.base_color.a);
    let light = clamp(luminance(apply_pbr_lighting(white).rgb), 0.0, 1.0);
    let tone = light * clamp(luminance(pbr.material.base_color.rgb), 0.0, 1.0);
    let distance = length(view.world_position - in.world_position.xyz);
    var covered = 0.0;
    if anchored {
        covered = coverage(uv, duv_dx, duv_dy, in.position.xy, tone, distance);
    } else {
        // No UVs to anchor to: strokes hold to the screen.
        covered = coverage(in.position.xy / 1024.0, vec2<f32>(1.0 / 1024.0, 0.0), vec2<f32>(0.0, 1.0 / 1024.0), in.position.xy, tone, distance);
    }
    let color = mix(ink.paper, ink.ink, covered);
    out.color = main_pass_post_lighting_processing(pbr, vec4<f32>(color.rgb, pbr.material.base_color.a));
    return out;
}
