//! Multisample just the chart texels at a stencil boundary. Cell paint stays discrete.
use super::{Strip, Vec2, chart_point, paint};

pub(super) fn coverage(points: &[[f32; 2]], p: Vec2, layer: &Strip, unit: Vec2, step: Vec2) -> f32 {
    let at = |x: f32, y: f32| chart_point(layer, (unit + Vec2::new(x, y)) * step);
    let radius = (layer.max.x - layer.min.x) * step.x * 0.5;
    let near = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .any(|(a, b)| {
            let (a, b) = (Vec2::from(*a), Vec2::from(*b));
            if p.x + radius < a.x.min(b.x) || p.x - radius > a.x.max(b.x) {
                return false;
            }
            let d = b - a;
            let t = ((p - a).dot(d) / d.length_squared()).clamp(0., 1.);
            p.distance_squared(a + d * t) < 1.
        });
    if !near {
        return if paint::inside(points, p) { 1. } else { 0. };
    }
    let mut hits = 0;
    for x in [-0.375, -0.125, 0.125, 0.375] {
        for y in [-0.375, -0.125, 0.125, 0.375] {
            hits += u32::from(paint::inside(points, at(x, y)));
        }
    }
    hits as f32 / 16.
}

#[test]
fn a_line_through_the_centre_of_a_texel_covers_half_its_area() {
    use crate::creature_kit::surface::{Surface, loft::Form};
    let surface = Surface::plain([50., 20., 12.], [110, 40, 80]);
    let form = Form::new(&surface, false).unwrap();
    let layer = &form.strips[0];
    let points = [[-4., -4.], [0., -4.], [0., 4.], [-4., 4.]];
    let step = Vec2::splat(0.01);
    let sample = |x| {
        let uv = Vec2::new(x, 50.);
        coverage(&points, chart_point(layer, uv * step), layer, uv, step)
    };
    assert_eq!(sample(50.), 0.5);
    assert_eq!(sample(51.), 0.);
    assert_eq!(sample(49.), 1.);
    assert_eq!(sample(45.), 1.);
    assert_eq!(sample(42.), 0.5);
}
