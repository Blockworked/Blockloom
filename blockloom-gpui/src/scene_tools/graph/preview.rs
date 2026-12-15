//! A small CPU preview of the same vec4 operations ShaderGraph emits to WESL.
//! No project shader is compiled or run here.
use super::surface::Surface;
use blockloom_core::material::{GraphEffect, GraphNode, ShaderGraph, hex_to_linear};
use gpui::{RenderImage, canvas, prelude::*, px};
use image::{Frame, Rgba, RgbaImage};
use std::sync::Arc;

type Color = [f32; 4];
const TIMES: [f32; 3] = [0., 0.5, 1.];

/// Only evaluate reachable nodes, once each per pixel. References may point
/// forward, so an editor reordering never changes the preview.
fn order(graph: &ShaderGraph) -> Option<Vec<usize>> {
    // Match the graph editor's node limit before recursive validation.
    if graph.nodes.len() > 128 {
        return None;
    }
    graph.validate().ok()?;
    let mut stack = vec![(graph.output, false)];
    let mut seen = vec![false; graph.nodes.len()];
    let mut order = Vec::new();
    while let Some((index, visited)) = stack.pop() {
        if visited {
            order.push(index);
        } else if !std::mem::replace(&mut seen[index], true) {
            stack.push((index, true));
            stack.extend(graph.nodes[index].refs().into_iter().map(|i| (i, false)));
        }
    }
    Some(order)
}

struct Sampler<'a> {
    graph: &'a ShaderGraph,
    effect: &'a GraphEffect,
    secondary: Color,
    surface: Arc<Surface>,
    order: Vec<usize>,
    values: Vec<Color>,
}
impl<'a> Sampler<'a> {
    fn new(graph: &'a ShaderGraph, effect: &'a GraphEffect, surface: Arc<Surface>) -> Option<Self> {
        Some(Self {
            graph,
            effect,
            order: order(graph)?,
            secondary: hex_to_linear(&effect.color),
            surface,
            values: vec![[0.; 4]; graph.nodes.len()],
        })
    }
    fn sample(&mut self, u: f32, v: f32, time: f32) -> Color {
        use GraphNode::*;
        if self.surface.rounded && (u - 0.5).powi(2) + (v - 0.5).powi(2) > 0.25 {
            return [0.; 4];
        }
        let [u, v] = self.surface.graph_uv(u, v);
        let n = &mut self.values;
        for &index in &self.order {
            n[index] = match self.graph.nodes[index] {
                Const { color } => color,
                Time => [time; 4],
                Uv => [u, v, 0., 1.],
                Base => self.surface.base(u, v),
                Secondary => self.secondary,
                Speed => [self.effect.speed; 4],
                Strength => [self.effect.strength; 4],
                X { x } => [n[x][0]; 4],
                Y { x } => [n[x][1]; 4],
                Add { a, b } => std::array::from_fn(|i| n[a][i] + n[b][i]),
                Mul { a, b } => std::array::from_fn(|i| n[a][i] * n[b][i]),
                Mix { a, b, t } => std::array::from_fn(|i| n[a][i] + (n[b][i] - n[a][i]) * n[t][i]),
                Sin { x } => n[x].map(f32::sin),
                Fract { x } => n[x].map(|a| a - a.floor()),
                Step { edge, x } => {
                    std::array::from_fn(|i| if n[x][i] < n[edge][i] { 0. } else { 1. })
                }
                Dot { a, b } => [(0..4).map(|i| n[a][i] * n[b][i]).sum(); 4],
                Smoothstep { lo, hi, x } => std::array::from_fn(|i| {
                    let span = n[hi][i] - n[lo][i];
                    if span == 0. {
                        return if n[x][i] < n[lo][i] { 0. } else { 1. };
                    }
                    let t = ((n[x][i] - n[lo][i]) / span).clamp(0., 1.);
                    t * t * (3. - 2. * t)
                }),
            };
        }
        n[self.graph.output]
    }

    fn render(mut self) -> RgbaImage {
        let timed = self
            .order
            .iter()
            .any(|&i| matches!(self.graph.nodes[i], GraphNode::Time));
        let panes = if timed { 3 } else { 1 };
        // Bound work for dense graphs and let the GPU scale the tile.
        let divisor = ((self.order.len() as f32 / 16.).sqrt().ceil() as u32).max(1);
        let width = 150 / panes / divisor;
        let height = 74 / divisor;
        RgbaImage::from_fn(width * panes, height, |x, y| {
            let column = x % width;
            if column == 0 && x > 0 {
                return Rgba([40, 40, 40, 255]);
            }
            let u = (column as f32 + 0.5) / width as f32;
            let v = (y as f32 + 0.5) / height as f32;
            let color = self.sample(u, v, TIMES[(x / width) as usize]);
            let check = if (x * divisor / 6 + y * divisor / 6) % 2 == 0 {
                0.1
            } else {
                0.22
            };
            pixel(color, check)
        })
    }
}

/// Graph output is linear RGBA. The GPUI image atlas takes BGRA bytes.
fn pixel([r, g, b, a]: Color, background: f32) -> Rgba<u8> {
    let alpha = a.clamp(0., 1.);
    let channel = |v: f32| {
        let c = v.clamp(0., 1.) * alpha + background * (1. - alpha);
        let srgb = if c <= 0.0031308 {
            12.92 * c
        } else {
            1.055 * c.powf(1. / 2.4) - 0.055
        };
        (srgb * 255.).round() as u8
    };
    Rgba([channel(b), channel(g), channel(r), 255])
}

struct Cached {
    graph: ShaderGraph,
    effect: GraphEffect,
    image: Option<Arc<RenderImage>>,
    surface: Arc<Surface>,
}

pub(super) fn preview(
    graph: &ShaderGraph,
    effect: &GraphEffect,
    surface: Arc<Surface>,
) -> impl gpui::IntoElement + use<> {
    let graph = graph.clone();
    let effect = effect.clone();
    canvas(
        move |_, window, cx| {
            let cache = window.use_state::<Option<Cached>>(cx, |_, cx| {
                cx.on_release(|item, cx| {
                    if let Some(image) = item.take().and_then(|v| v.image) {
                        cx.drop_image(image, None);
                    }
                })
                .detach();
                None
            });
            if let Some(previous) = cache.read(cx)
                && previous.graph == graph
                && previous.effect == effect
                && Arc::ptr_eq(&previous.surface, &surface)
            {
                return previous.image.clone();
            }
            let image = Sampler::new(&graph, &effect, surface.clone())
                .map(|s| Arc::new(RenderImage::new(vec![Frame::new(s.render())])));
            cache.update(cx, |previous, cx| {
                let old = previous.replace(Cached {
                    graph,
                    effect,
                    image: image.clone(),
                    surface,
                });
                if let Some(old) = old.and_then(|c| c.image) {
                    cx.drop_image(old, Some(window));
                }
            });
            image
        },
        |bounds, image, window, _| {
            if let Some(image) = image {
                let _ = window.paint_image(bounds, bounds, px(5.).into(), image, 0, false);
            }
        },
    )
    .w(px(150.))
    .h(px(74.))
    .flex_none()
}

#[cfg(test)]
mod tests {
    use super::{GraphEffect, GraphNode::*, Sampler, ShaderGraph, order, pixel};

    #[test]
    fn graph_preview_honors_forward_references_and_linear_uniforms() {
        let graph = ShaderGraph {
            nodes: vec![Mix { a: 1, b: 2, t: 3 }, Base, Secondary, X { x: 4 }, Uv],
            output: 0,
        };
        let effect = GraphEffect {
            color: "#804000".into(),
            ..Default::default()
        };
        let mut s = Sampler::new(&graph, &effect, Default::default()).unwrap();
        assert_eq!(s.sample(0., 0.5, 0.), [1.; 4]);
        assert_eq!(pixel(s.sample(1., 0.5, 0.), 0.).0, [0, 64, 128, 255]);
        assert_eq!(pixel([1., 0., 0., 0.], 0.).0, [0, 0, 0, 255]);
    }

    #[test]
    fn graph_preview_applies_effect_parameters_and_broadcasts_scalars() {
        let graph = ShaderGraph {
            nodes: vec![
                Uv,
                Y { x: 0 },
                Speed,
                Mul { a: 1, b: 2 },
                Strength,
                Step { edge: 4, x: 3 },
                Dot { a: 0, b: 0 },
                Const { color: [0.; 4] },
                Const { color: [1.; 4] },
                Smoothstep { lo: 7, hi: 8, x: 3 },
                Sin { x: 7 },
                Add { a: 5, b: 9 },
                Add { a: 6, b: 10 },
                Add { a: 11, b: 12 },
            ],
            output: 13,
        };
        let effect = GraphEffect {
            speed: 2.,
            strength: 0.5,
            ..Default::default()
        };
        let mut s = Sampler::new(&graph, &effect, Default::default()).unwrap();
        // dot(uv, uv) = 1.3125 including alpha. step(0.5, 0.5) = 1.
        assert_eq!(s.sample(0.5, 0.25, 0.), [2.8125; 4]);
    }

    #[test]
    fn graph_preview_fract_and_animation_match_shader_semantics() {
        let graph = ShaderGraph {
            nodes: vec![
                Time,
                Const { color: [-0.25; 4] },
                Add { a: 0, b: 1 },
                Fract { x: 2 },
            ],
            output: 3,
        };
        let effect = GraphEffect::default();
        let mut s = Sampler::new(&graph, &effect, Default::default()).unwrap();
        assert_eq!(s.sample(0., 0., 0.), [0.75; 4]);
        let pixels = s.render();
        assert_ne!(pixels.get_pixel(20, 3), pixels.get_pixel(70, 3));
        assert!(
            order(&ShaderGraph {
                nodes: vec![Sin { x: 0 }],
                output: 0
            })
            .is_none()
        );
        assert!(
            order(&ShaderGraph {
                nodes: vec![Y { x: 1 }],
                output: 0
            })
            .is_none()
        );
    }
}

#[test]
fn circle_look_masks_graph_output_and_supplies_base_tint() {
    let look = blockloom_core::scene::Visual::Circle {
        color: "#4090ff".into(),
        radius: 12.,
    };
    let surface = Surface::new(Some(&look), false, Default::default()).0;
    let effect = GraphEffect::default();
    let graph = effect.starter_graph();
    let mut sample = Sampler::new(&graph, &effect, Arc::new(surface)).unwrap();
    assert_eq!(sample.sample(0., 0., 0.), [0.; 4]);
    assert_eq!(
        pixel(sample.sample(0.5, 0.5, 0.), 0.).0,
        [255, 144, 64, 255]
    );
}
