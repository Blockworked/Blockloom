// The rim of an eye's picture. `hidden` and `thinned` keep pixels from being
// drawn, by putting them nearest of all in the depth, and `fill` colors the
// thinned ones from their neighbors.

struct Lens {
    // A direction's x and y at one meter ahead, onto the picture: scale, offset.
    onto: vec4<f32>,
    // Picture size in pixels, then how far from straight ahead is all drawn.
    size: vec4<f32>,
}

@group(0) @binding(0) var<uniform> lens: Lens;
@group(0) @binding(1) var screen: texture_2d<f32>;

// Every other block of 2x2 pixels, past the part that is all drawn. GPUs shade
// in blocks of that size, so a smaller pattern would save nothing.
fn left_out(pixel: vec2<i32>) -> bool {
    let ndc = (vec2<f32>(pixel) + 0.5) / lens.size.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let toward = (ndc - lens.onto.zw) / lens.onto.xy;
    let block = pixel / 2;
    return ((block.x + block.y) & 1) == 1 && length(toward) > lens.size.z;
}

@vertex
fn hidden(@location(0) toward: vec2<f32>) -> @builtin(position) vec4<f32> {
    // Reverse-Z: 1 is the near plane.
    return vec4<f32>(toward * lens.onto.xy + lens.onto.zw, 1.0, 1.0);
}

@vertex
fn everywhere(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32(index & 1u), f32(index >> 1u));
    return vec4<f32>(corner * 4.0 - 1.0, 1.0, 1.0);
}

@fragment
fn thinned(@builtin(position) position: vec4<f32>) {
    if !left_out(vec2<i32>(position.xy)) {
        discard;
    }
}

@fragment
fn fill(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(position.xy);
    if !left_out(pixel) {
        return textureLoad(screen, pixel, 0);
    }
    // The four blocks around this one are drawn. Each side's nearest pixel is
    // one away or two.
    let near = (pixel & vec2<i32>(1)) * 2 - 1;
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var axis = 0; axis < 2; axis++) {
        let step = vec2<i32>(1 - axis, axis) * near;
        let ends = array(pixel + step, pixel - 2 * step);
        let on = vec2(on_screen(ends[0]), on_screen(ends[1]));
        let a = textureLoad(screen, select(ends[1], ends[0], on.x), 0);
        let b = textureLoad(screen, select(ends[0], ends[1], on.y), 0);
        // Along an edge the two ends look the same, and across it they don't.
        let gap = a.rgb - b.rgb;
        let bright = a.rgb + b.rgb;
        let weight = 1.0 / (0.0001 + dot(gap, gap) / (0.0001 + dot(bright, bright)));
        sum += mix(a, b, 1.0 / 3.0) * weight;
        total += weight;
    }
    return sum / total;
}

fn on_screen(pixel: vec2<i32>) -> bool {
    return all(pixel >= vec2<i32>(0)) && all(pixel < vec2<i32>(lens.size.xy));
}
