//! The vector source is shared with Loom. The player only needs the flattened PNG.
mod svg;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageEncoder, RgbaImage, codecs::png::PngEncoder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tiny_skia::{
    FillRule, IntSize, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke,
    Transform,
};

pub(super) type Pt = [f32; 2];
pub(super) const MAX_SHAPES: usize = 512;
pub(super) const MAX_BRUSH: usize = 8192;
pub(super) const MAX_CORNERS: usize = 512;
pub(super) const MAX_POINTS: usize = 32768;
const LIMIT: f32 = 65536.;
const MAX_BACKGROUND: usize = 8 * 1024 * 1024;
const BACKGROUND: &str = "data:image/png;base64,";
const BAD_SOURCE: &str = "Invalid drawing data: open an intact copy of this image.";
const BAD_SIZE: &str = "Invalid size: use 1 to 8192 px per side and at most 16 megapixels.";

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Kind {
    Rect,
    Ellipse,
    Line,
    Brush,
    Polygon,
}

#[derive(Clone, Copy)]
pub(super) enum TransformShape {
    FlipX,
    FlipY,
    Rotate,
}

impl Kind {
    pub fn can_fill(self) -> bool {
        matches!(self, Self::Rect | Self::Ellipse | Self::Polygon)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Rect => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Line => "Line",
            Self::Brush => "Brush",
            Self::Polygon => "Polygon",
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(super) struct Style {
    pub fill: Option<String>,
    pub stroke: Option<String>,
    pub width: f32,
    pub opacity: f32,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: Some("#4C97FF".into()),
            stroke: Some("#4C97FF".into()),
            width: 6.,
            opacity: 1.,
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(super) struct Shape {
    pub kind: Kind,
    pub points: Vec<Pt>,
    #[serde(flatten)]
    pub style: Style,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub(super) struct Board {
    pub width: u32,
    pub height: u32,
    pub shapes: Vec<Shape>,
}

impl Default for Board {
    fn default() -> Self {
        Self {
            width: 512,
            height: 512,
            shapes: Vec::new(),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Source {
    version: u8,
    #[serde(flatten)]
    board: Board,
    #[serde(skip_serializing_if = "Option::is_none")]
    background: Option<String>,
}

pub(super) struct Background {
    original: RgbaImage,
    preview: Pixmap,
}

pub(super) fn color(text: &str) -> Option<u32> {
    let s = text.strip_prefix('#')?;
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(s, 16).ok()
}

fn png(width: u32, height: u32, pixels: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(pixels, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|_| "Image encoding failed: try a smaller canvas.")?;
    Ok(bytes)
}

fn dimensions(width: u32, height: u32) -> Result<(), &'static str> {
    if !(1..=8192).contains(&width)
        || !(1..=8192).contains(&height)
        || width * height > 16 * 1024 * 1024
    {
        return Err(BAD_SIZE);
    }
    Ok(())
}

impl Background {
    fn new(original: RgbaImage) -> Self {
        let mut data = original.as_raw().clone();
        for p in data.as_chunks_mut::<4>().0 {
            let a = u16::from(p[3]);
            for channel in &mut p[..3] {
                *channel = ((u16::from(*channel) * a + 127) / 255) as u8;
            }
        }
        let size = IntSize::from_wh(original.width(), original.height()).unwrap();
        Self {
            original,
            preview: Pixmap::from_vec(data, size).unwrap(),
        }
    }

    fn decode(data: String) -> Result<RgbaImage, &'static str> {
        let bytes = STANDARD
            .decode(data.strip_prefix(BACKGROUND).ok_or(BAD_SOURCE)?)
            .map_err(|_| BAD_SOURCE)?;
        if bytes.len() > MAX_BACKGROUND || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err(BAD_SOURCE);
        }
        super::super::thumbnails::decode_source(&bytes).map(|image| image.into_rgba8())
    }

    fn encode(&self) -> Result<String, &'static str> {
        let pixels = &self.original;
        let bytes = png(pixels.width(), pixels.height(), pixels.as_raw())?;
        if bytes.len() > MAX_BACKGROUND {
            return Err("Background exceeds 8 MB: start with a smaller image.");
        }
        Ok(format!("{BACKGROUND}{}", STANDARD.encode(bytes)))
    }
}

impl Board {
    pub fn load(
        source: Option<Value>,
        original: Option<RgbaImage>,
    ) -> Result<(Self, Option<Arc<Background>>), &'static str> {
        let (board, background) = if let Some(source) = source {
            let source: Source = serde_json::from_value(source).map_err(|_| BAD_SOURCE)?;
            if source.version != 1 {
                return Err("Unsupported drawing version: update Blockloom and reopen the image.");
            }
            source.board.validate()?;
            (
                source.board,
                source.background.map(Background::decode).transpose()?,
            )
        } else {
            let (width, height) = original
                .as_ref()
                .map_or((512, 512), |image| image.dimensions());
            dimensions(width, height)?;
            (
                Self {
                    width,
                    height,
                    shapes: Vec::new(),
                },
                original,
            )
        };
        if let Some(image) = &background
            && image.dimensions() != (board.width, board.height)
        {
            return Err(BAD_SOURCE);
        }
        Ok((
            board,
            background.map(|image| Arc::new(Background::new(image))),
        ))
    }

    pub fn point_count(&self) -> usize {
        self.shapes.iter().map(|shape| shape.points.len()).sum()
    }

    fn validate(&self) -> Result<(), &'static str> {
        dimensions(self.width, self.height)?;
        if self.shapes.len() > MAX_SHAPES
            || self.point_count() > MAX_POINTS
            || !self.shapes.iter().all(Shape::valid)
        {
            return Err(BAD_SOURCE);
        }
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), &'static str> {
        dimensions(width, height)?;
        let sx = width as f32 / self.width as f32;
        let sy = height as f32 / self.height as f32;
        for shape in &mut self.shapes {
            for p in &mut shape.points {
                *p = bounded([p[0] * sx, p[1] * sy]);
            }
            shape.style.width = (shape.style.width * (sx * sy).sqrt()).clamp(1., 256.);
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    pub fn top(&self, p: Pt, tolerance: f32) -> Option<usize> {
        self.shapes.iter().rposition(|s| s.hit(p, tolerance))
    }

    pub fn paint(&self, out: &mut Pixmap, background: Option<&Background>, transform: Transform) {
        if let Some(base) = background {
            out.draw_pixmap(
                0,
                0,
                base.preview.as_ref(),
                &PixmapPaint::default(),
                transform,
                None,
            );
        }
        for shape in &self.shapes {
            shape.paint(out, transform);
        }
    }

    pub fn sample(&self, p: Pt, background: Option<&Background>) -> Option<String> {
        let mut pixel = Pixmap::new(1, 1)?;
        self.paint(
            &mut pixel,
            background,
            Transform::from_translate(-p[0].floor(), -p[1].floor()),
        );
        let c = pixel.pixel(0, 0)?.demultiply();
        let (r, g, b, a) = (c.red(), c.green(), c.blue(), c.alpha());
        (a > 0).then(|| format!("#{r:02X}{g:02X}{b:02X}"))
    }

    pub fn export(self, background: Option<&Background>) -> Result<(Value, Vec<u8>), &'static str> {
        self.validate()?;
        let mut out = Pixmap::new(self.width, self.height).ok_or(BAD_SIZE)?;
        self.paint(&mut out, None, Transform::identity());
        let mut pixels = out.take_demultiplied();
        // Keep the base's original colors where the vector overlay is transparent.
        if let Some(base) = background {
            use image::Pixel;
            for (dst, src) in pixels
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(base.original.pixels())
            {
                let mut color = *src;
                color.blend(image::Rgba::from_slice(dst));
                dst.copy_from_slice(&color.0);
            }
        }
        let bytes = png(self.width, self.height, &pixels)?;
        let source = Source {
            version: 1,
            board: self,
            background: background.map(Background::encode).transpose()?,
        };
        Ok((serde_json::to_value(source).map_err(|_| BAD_SOURCE)?, bytes))
    }
}

pub(super) fn bounded(point: Pt) -> Pt {
    point.map(|n| n.clamp(-LIMIT, LIMIT))
}

fn distance_to_segment([x, y]: Pt, [ax, ay]: Pt, [bx, by]: Pt) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy).max(1e-9)).clamp(0., 1.);
    (x - ax - t * dx).hypot(y - ay - t * dy)
}

pub(super) fn constrain(start: Pt, p: Pt, line: bool) -> Pt {
    let [dx, dy] = [p[0] - start[0], p[1] - start[1]];
    if line {
        let step = std::f32::consts::FRAC_PI_4;
        let a = (dy.atan2(dx) / step).round() * step;
        let length = dx.hypot(dy);
        [start[0] + length * a.cos(), start[1] + length * a.sin()]
    } else {
        let side = dx.abs().max(dy.abs());
        [start[0] + side.copysign(dx), start[1] + side.copysign(dy)]
    }
}

impl Shape {
    pub fn start(kind: Kind, at: Pt, mut style: Style) -> Self {
        if !kind.can_fill() {
            if style.stroke.is_none() {
                style.stroke = style.fill.clone();
            }
            style.fill = None;
        }
        Self {
            kind,
            points: if kind == Kind::Brush {
                vec![at]
            } else {
                vec![at, at]
            },
            style,
        }
    }

    fn valid(&self) -> bool {
        let style = &self.style;
        let count = self.points.len();
        (match self.kind {
            Kind::Brush => (1..=MAX_BRUSH).contains(&count),
            Kind::Polygon => (3..=MAX_CORNERS).contains(&count),
            _ => count == 2,
        }) && self.points.iter().flatten().all(|n| n.abs() <= LIMIT)
            && (1.0..=256.).contains(&style.width)
            && (0.01..=1.).contains(&style.opacity)
            && (style.fill.is_some() || style.stroke.is_some())
            && (self.kind.can_fill() || style.fill.is_none())
            && style
                .fill
                .iter()
                .chain(&style.stroke)
                .all(|s| color(s).is_some())
    }

    pub fn bounds(&self) -> [Pt; 2] {
        let [mut lo, mut hi] = [self.points[0]; 2];
        for point in &self.points {
            for axis in 0..2 {
                lo[axis] = lo[axis].min(point[axis]);
                hi[axis] = hi[axis].max(point[axis]);
            }
        }
        [lo, hi]
    }

    pub fn handles(&self) -> Vec<Pt> {
        if self.kind == Kind::Line || self.points.len() == 1 {
            return if self.kind == Kind::Line {
                self.points.clone()
            } else {
                vec![]
            };
        }
        let [[x, y], [r, b]] = self.bounds();
        vec![[x, y], [r, y], [r, b], [x, b]]
    }

    pub fn vertices(&self) -> std::borrow::Cow<'_, [Pt]> {
        match self.kind {
            Kind::Polygon | Kind::Brush if self.points.len() > 1 => (&self.points[..]).into(),
            _ => self.handles().into(),
        }
    }

    pub fn edge_at(&self, at: Pt, tolerance: f32) -> Option<usize> {
        if self.kind != Kind::Polygon {
            return None;
        }
        let mut nearest = tolerance;
        let mut edge = None;
        for (i, &a) in self.points.iter().enumerate() {
            let b = self.points[(i + 1) % self.points.len()];
            let distance = distance_to_segment(at, a, b);
            if distance < nearest {
                nearest = distance;
                edge = Some(i);
            }
        }
        edge
    }

    pub fn translate(&mut self, delta: Pt) {
        for p in &mut self.points {
            *p = bounded([p[0] + delta[0], p[1] + delta[1]]);
        }
    }

    pub fn transform(&mut self, operation: TransformShape) {
        let [[l, t], [r, b]] = self.bounds();
        let (cx, cy) = ((l + r) * 0.5, (t + b) * 0.5);
        for p in &mut self.points {
            let [x, y] = *p;
            *p = bounded(match operation {
                TransformShape::FlipX => [l + r - x, y],
                TransformShape::FlipY => [x, t + b - y],
                TransformShape::Rotate => [cx - y + cy, cy + x - cx],
            });
        }
    }

    pub fn resize(&mut self, handle: usize, point: Pt, shift: bool) {
        if self.kind == Kind::Line {
            self.points[handle] = bounded(if shift {
                constrain(self.points[1 - handle], point, true)
            } else {
                point
            });
            return;
        }
        let corners = self.handles();
        let anchor = corners[(handle + 2) % 4];
        let mut scale = [1., 1.];
        for axis in 0..2 {
            let span = corners[handle][axis] - anchor[axis];
            if span.abs() > 0.0001 {
                let k = (point[axis] - anchor[axis]) / span;
                scale[axis] = k.abs().max(0.001).copysign(k);
            }
        }
        if shift {
            let largest = scale[0].abs().max(scale[1].abs());
            scale = scale.map(|n| largest.copysign(n));
        }
        for p in &mut self.points {
            for axis in 0..2 {
                p[axis] =
                    (anchor[axis] + (p[axis] - anchor[axis]) * scale[axis]).clamp(-LIMIT, LIMIT);
            }
        }
    }

    fn hit(&self, [x, y]: Pt, tolerance: f32) -> bool {
        let radius = tolerance
            + if self.style.stroke.is_some() {
                self.style.width * 0.5
            } else {
                0.
            };
        if self.kind == Kind::Polygon {
            if self.edge_at([x, y], radius).is_some() {
                return true;
            }
            // Match the nonzero fill rule used by SVG, Canvas and tiny-skia.
            let mut winding = 0;
            for (i, &[ax, ay]) in self.points.iter().enumerate() {
                let [bx, by] = self.points[(i + 1) % self.points.len()];
                let side = (bx - ax) * (y - ay) - (by - ay) * (x - ax);
                if ay <= y && by > y && side > 0. {
                    winding += 1;
                } else if by <= y && ay > y && side < 0. {
                    winding -= 1;
                }
            }
            return self.style.fill.is_some() && winding != 0;
        }
        if !self.kind.can_fill() {
            return if self.points.len() == 1 {
                (x - self.points[0][0]).hypot(y - self.points[0][1]) <= radius
            } else {
                self.points
                    .windows(2)
                    .any(|p| distance_to_segment([x, y], p[0], p[1]) <= radius)
            };
        }
        let [[l, t], [r, b]] = self.bounds();
        let inside = |d: f32| {
            let rx = (r - l) * 0.5 + d;
            let ry = (b - t) * 0.5 + d;
            if rx <= 0. || ry <= 0. {
                return false;
            }
            let dx = (x - (l + r) * 0.5).abs();
            let dy = (y - (t + b) * 0.5).abs();
            if self.kind == Kind::Ellipse {
                (dx / rx).hypot(dy / ry) <= 1.
            } else {
                dx <= rx && dy <= ry
            }
        };
        inside(radius) && (self.style.fill.is_some() || !inside(-radius))
    }

    fn paint(&self, out: &mut Pixmap, transform: Transform) {
        let [x, y] = self.points[0];
        let dot = self.points.len() == 1;
        let path = if dot {
            PathBuilder::from_circle(x, y, self.style.width * 0.5)
        } else if matches!(self.kind, Kind::Rect | Kind::Ellipse) {
            let [[l, t], [r, b]] = self.bounds();
            if l == r || t == b {
                return;
            }
            let Some(rect) = Rect::from_ltrb(l, t, r, b) else {
                return;
            };
            if self.kind == Kind::Rect {
                Some(PathBuilder::from_rect(rect))
            } else {
                PathBuilder::from_oval(rect)
            }
        } else {
            let mut path = PathBuilder::new();
            path.move_to(x, y);
            for &[x, y] in &self.points[1..] {
                path.line_to(x, y);
            }
            if self.kind == Kind::Polygon {
                path.close();
            }
            path.finish()
        };
        let Some(path) = path else {
            return;
        };
        let paint = |text: &str| {
            let [_, r, g, b] = color(text).unwrap().to_be_bytes();
            let mut paint = Paint::default();
            paint.set_color_rgba8(r, g, b, (self.style.opacity * 255.).round() as u8);
            paint
        };
        let fill = if dot {
            &self.style.stroke
        } else {
            &self.style.fill
        };
        if let Some(c) = fill {
            out.fill_path(&path, &paint(c), FillRule::Winding, transform, None);
        }
        if !dot && let Some(c) = &self.style.stroke {
            let stroke = Stroke {
                width: self.style.width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            out.stroke_path(&path, &paint(c), &stroke, transform, None);
        }
    }
}
