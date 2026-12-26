//! Orthographic preview. The depth buffer records the frontmost part for picking.
use super::geometry::Model;
use blockstitch_gpui::controls::Kit;
use glam::{Quat, Vec2, Vec3};
use gpui::{prelude::*, *};
use image::{Frame, RgbaImage};
use std::{cell::RefCell, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
    center: Vec3,
    diameter: f32,
    floor: f32,
}

impl Camera {
    pub fn new(model: &Model) -> Self {
        let mut view = Self {
            yaw: 35.,
            pitch: 25.,
            zoom: 1.,
            center: Vec3::ZERO,
            diameter: 1.,
            floor: -0.5,
        };
        view.fit(model);
        view
    }

    pub fn fit(&mut self, model: &Model) {
        let (low, high) = model.mesh().bounds();
        self.center = (low + high) * 0.5;
        self.diameter = (high - low).length().max(0.01);
        self.floor = low.y - self.center.y;
    }

    fn orientation(self) -> Quat {
        Quat::from_rotation_y(self.yaw.to_radians())
            * Quat::from_rotation_x(-self.pitch.to_radians())
    }

    fn scale(self, size: Vec2) -> f32 {
        size.min_element().max(1.) * 0.82 * self.zoom / self.diameter
    }

    fn project(self, size: Vec2, point: Vec3) -> Vec2 {
        let local = self.orientation().conjugate() * (point - self.center);
        size * 0.5 + local.truncate() * Vec2::new(1., -1.) * self.scale(size)
    }

    fn shift(self, size: Vec2, drag: Vec2) -> Vec3 {
        self.orientation() * Vec3::new(drag.x, -drag.y, 0.) / self.scale(size)
    }

    pub fn moved_part(self, origin: Vec3, size: Vec2, drag: Vec2) -> Vec3 {
        let delta = self.shift(size, drag);
        let next = (origin + delta).clamp(Vec3::splat(-100.), Vec3::splat(100.));
        // A planar drag leaves the third coordinate at its original precision.
        Vec3::select(
            delta.abs().cmplt(Vec3::splat(0.0001)),
            origin,
            (next * 1000.).round() / 1000.,
        )
    }

    pub fn pan(mut self, size: Vec2, by: Vec2) -> Self {
        let delta = self.shift(size, by);
        self.center -= delta;
        self.floor += delta.y;
        self
    }

    pub fn axes(self, kit: &Kit) -> Div {
        let inverse = self.orientation().conjugate();
        let mut axes = div()
            .absolute()
            .left(px(8.))
            .bottom(px(8.))
            .size(px(74.))
            .text_size(px(11.))
            .text_color(kit.c("text"));
        for (label, axis) in [("X", Vec3::X), ("Y", Vec3::Y), ("Z", Vec3::Z)] {
            let offset = (inverse * axis).truncate() * Vec2::new(1., -1.);
            if offset.length() < 0.15 {
                continue;
            }
            let color = kit.c("textDim");
            axes = axes
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            let mut line = PathBuilder::stroke(px(1.5));
                            let origin = bounds.origin + point(px(37.), px(37.));
                            line.move_to(origin);
                            line.line_to(origin + point(px(offset.x * 20.), px(offset.y * 20.)));
                            if let Ok(path) = line.build() {
                                window.paint_path(path, color);
                            }
                        },
                    )
                    .absolute()
                    .size_full(),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(33. + offset.x * 29.))
                        .top(px(29. + offset.y * 29.))
                        .child(label),
                );
        }
        axes
    }

    fn grid(self, bounds: Bounds<Pixels>, color: Hsla, window: &mut Window) {
        let size = dimensions(bounds);
        let step = self.diameter / 8.;
        let offset = (self.center / step).round() * step - self.center;
        let at = |x: f32, z: f32| {
            let p = self.project(
                size,
                self.center + Vec3::new(x * step + offset.x, self.floor, z * step + offset.z),
            );
            bounds.origin + point(px(p.x), px(p.y))
        };
        let mut path = PathBuilder::stroke(px(1.));
        let extent = (32. / self.zoom).clamp(12., 96.).ceil();
        for i in -(extent as i32)..=extent as i32 {
            let i = i as f32;
            path.move_to(at(-extent, i));
            path.line_to(at(extent, i));
            path.move_to(at(i, -extent));
            path.line_to(at(i, extent));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

fn dimensions(bounds: Bounds<Pixels>) -> Vec2 {
    Vec2::new(bounds.size.width.into(), bounds.size.height.into())
}

const EMPTY: u8 = u8::MAX;

struct Raster {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    parts: Vec<u8>,
    depth: Vec<f32>,
}

impl Raster {
    fn draw(size: Vec2, model: &Model, view: Camera, selected: usize, outline: [u8; 3]) -> Self {
        let width = size.x as usize;
        let height = size.y as usize;
        let mut raster = Self {
            width,
            height,
            pixels: vec![0; width * height * 4],
            parts: vec![EMPTY; width * height],
            depth: vec![f32::NEG_INFINITY; width * height],
        };
        let mesh = model.mesh();
        let camera = view.orientation().conjugate();
        let light = Vec3::new(-0.4, 0.75, 0.55).normalize();
        let colors: Vec<_> = model
            .parts
            .iter()
            .map(|part| {
                let [b, g, r, _] = u32::from_str_radix(&part.color[1..], 16)
                    .unwrap()
                    .to_le_bytes();
                Vec3::new(f32::from(b), f32::from(g), f32::from(r))
            })
            .collect();
        let points: Vec<_> = mesh
            .vertices
            .iter()
            .map(|v| {
                let local = camera * (v.point - view.center);
                let pixel = size * 0.5 + local.truncate() * Vec2::new(1., -1.) * view.scale(size);
                let shade = 0.62 + 0.44 * (camera * v.normal).dot(light).max(0.);
                (pixel.extend(local.z), shade)
            })
            .collect();
        for face in mesh.triangles {
            let part = mesh.vertices[usize::from(face[0])].part;
            raster.face(
                face.map(|i| points[usize::from(i)]),
                part as u8,
                colors[part],
            );
        }
        if selected >= model.parts.len() {
            return raster;
        }
        let radius = (size.min_element() / 320.).round().clamp(1., 4.) as usize;
        for (i, &id) in raster.parts.iter().enumerate() {
            if usize::from(id) != selected {
                continue;
            }
            let x = i % width;
            let y = i / width;
            if (x >= radius && raster.parts[i - radius] != id)
                || (x + radius < width && raster.parts[i + radius] != id)
                || (y >= radius && raster.parts[i - radius * width] != id)
                || (y + radius < height && raster.parts[i + radius * width] != id)
            {
                raster.pixels[4 * i..4 * i + 3].copy_from_slice(&outline);
            }
        }
        raster
    }

    fn image(self) -> (Arc<RenderImage>, Vec<u8>) {
        let frame =
            RgbaImage::from_raw(self.width as u32, self.height as u32, self.pixels).unwrap();
        (
            Arc::new(RenderImage::new(vec![Frame::new(frame)])),
            self.parts,
        )
    }

    fn face(&mut self, [(a, ia), (b, ib), (c, ic)]: [(Vec3, f32); 3], part: u8, color: Vec3) {
        let ab = b - a;
        let ac = c - a;
        let area = ab.x * ac.y - ab.y * ac.x;
        if area >= -0.0001 {
            return;
        }
        let low = a.min(b).min(c);
        let high = a.max(b).max(c).ceil();
        for y in low.y as usize..self.height.min(high.y as usize) {
            let dy = y as f32 + 0.5 - a.y;
            for x in low.x as usize..self.width.min(high.x as usize) {
                let dx = x as f32 + 0.5 - a.x;
                let u = (dx * ac.y - dy * ac.x) / area;
                let v = (dy * ab.x - dx * ab.y) / area;
                if u < -0.00001 || v < -0.00001 || u + v > 1.00001 {
                    continue;
                }
                let depth = a.z + u * ab.z + v * ac.z;
                let i = y * self.width + x;
                if depth < self.depth[i] {
                    continue;
                }
                self.depth[i] = depth;
                self.parts[i] = part;
                let shade = ia + u * (ib - ia) + v * (ic - ia);
                let [b, g, r] = (color * shade).to_array().map(|c| c as u8);
                self.pixels[4 * i..4 * i + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
    }
}

pub(super) fn thumbnail(model: &Model) -> Arc<RenderImage> {
    Raster::draw(
        Vec2::splat(128.),
        model,
        Camera::new(model),
        usize::MAX,
        [0; 3],
    )
    .image()
    .0
}

struct Paint {
    image: Arc<RenderImage>,
    ids: Vec<u8>,
    size: Vec2,
    model: Model,
    selected: usize,
    view: Camera,
}

#[derive(Default, Clone)]
pub(super) struct Preview {
    bounds: Rc<std::cell::Cell<Bounds<Pixels>>>,
    cache: Rc<RefCell<Option<Paint>>>,
}

impl Preview {
    pub fn release(&self, cx: &mut App) {
        if let Some(old) = self.cache.take() {
            cx.drop_image(old.image, None);
        }
    }

    pub fn size(&self) -> Vec2 {
        dimensions(self.bounds.get())
    }

    pub fn pick(&self, position: Point<Pixels>) -> Option<usize> {
        let bounds = self.bounds.get();
        if !bounds.contains(&position) {
            return None;
        }
        let cached = self.cache.borrow();
        let frame = cached.as_ref()?;
        let local = position - bounds.origin;
        let pixel = Vec2::new(local.x.into(), local.y.into()) * frame.size / self.size();
        if pixel.x >= frame.size.x || pixel.y >= frame.size.y {
            return None;
        }
        let index = pixel.y as usize * frame.size.x as usize + pixel.x as usize;
        let id = *frame.ids.get(index)?;
        (id != EMPTY).then_some(id as usize)
    }

    pub fn draw(
        &self,
        model: &Model,
        selected: usize,
        view: Camera,
        interactive: bool,
        kit: &Kit,
    ) -> AnyElement {
        let grid = kit.c("borderSoft");
        let accent = kit.c("accent").to_rgb();
        let outline = [accent.b, accent.g, accent.r].map(|c| (c * 255.) as u8);
        let model = model.clone();
        let preview = self.clone();
        canvas(
            move |bounds, window, cx| {
                preview.bounds.set(bounds);
                let size = preview.size();
                // The atlas filters the two samples per axis once the drag settles.
                let limit = if interactive { 640. } else { 2048. };
                let size = (size * (limit / size.max_element().max(1.)).min(2.))
                    .round()
                    .max(Vec2::ONE);
                let mut cache = preview.cache.borrow_mut();
                if let Some(previous) = &*cache
                    && previous.size == size
                    && previous.model == model
                    && previous.selected == selected
                    && previous.view == view
                {
                    return previous.image.clone();
                }
                let (image, ids) = Raster::draw(size, &model, view, selected, outline).image();
                if let Some(old) = cache.replace(Paint {
                    image: image.clone(),
                    ids,
                    size,
                    model,
                    selected,
                    view,
                }) {
                    cx.drop_image(old.image, Some(window));
                }
                image
            },
            move |rect, image, window, _| {
                window.with_content_mask(Some(ContentMask { bounds: rect }), |window| {
                    view.grid(rect, grid, window);
                    let _ = window.paint_image(rect, rect, px(0.).into(), image, 0, false);
                });
            },
        )
        .size_full()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn frontmost_part_wins_picking_even_when_it_is_first_in_the_list() {
        let mut model = Model::default();
        model.parts.push(model.parts[0].clone());
        model.parts[0].position.z = 2.;
        let mut view = Camera::new(&model);
        view.yaw = 0.;
        view.pitch = 0.;
        let image = Raster::draw(Vec2::splat(100.), &model, view, 1, [0; 3]);
        assert_eq!(image.parts[5050], 0);
        assert_eq!(image.parts[0], EMPTY);
        view.yaw = 180.;
        assert_eq!(
            Raster::draw(Vec2::splat(100.), &model, view, 0, [0; 3]).parts[5050],
            1
        );
    }

    #[test]
    fn front_drag_keeps_the_original_depth() {
        let mut view = Camera::new(&Model::default());
        view.yaw = 0.;
        view.pitch = 0.;
        let origin = Vec3::new(1., 2., 0.12345);
        let moved = view.moved_part(origin, Vec2::splat(800.), Vec2::new(-10., 10.));
        assert_eq!(moved.z, origin.z);
        assert!(moved.x < origin.x && moved.y < origin.y);
    }

    #[test]
    fn move_is_inverse_of_projection() {
        let view = Camera::new(&Model::default());
        let size = Vec2::new(600., 400.);
        let delta = Vec2::new(-15., 34.);
        let moved = view.shift(size, delta);
        let screen = view.project(size, moved) - view.project(size, Vec3::ZERO);
        assert!((screen - delta).length() < 0.001);
    }
}
