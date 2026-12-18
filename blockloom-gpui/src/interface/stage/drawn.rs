//! The stage paints the interface core's own draw list, so the designer
//! shows a screen laid out and drawn exactly as the player draws it. The
//! boxes for picking and the resize grips come from the same layout.
use super::rotation;
use blockloom_core::ui::UiDocument;
use blockloom_ui::{Draw, DrawList, Part, Screen, Viewport, paint::Rgba};
use gpui::*;
use std::collections::{HashMap, HashSet};

/// The family the core shapes with, registered with GPUI on first paint.
const FAMILY: &str = "Fira Mono";

/// One designer widget the core placed, in physical pixels of the scene.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Boxed {
    pub index: usize,
    pub size: [f32; 2],
    /// Box centre to scene, as `Affine2` columns.
    pub transform: [f32; 6],
    /// The nearest placed ancestor, for turning a drag into its plane.
    pub parent: Option<usize>,
}

/// A screen as the core lays it out and paints it at one zoom.
#[derive(Default)]
pub(super) struct Scene {
    pub draws: DrawList,
    /// Back to front.
    pub boxes: Vec<Boxed>,
}

/// The document without the widgets the hierarchy hides, or anything
/// inside them.
pub(super) fn shown(doc: &UiDocument, hidden: &HashSet<String>) -> UiDocument {
    let mut out = doc.clone();
    if hidden.is_empty() {
        return out;
    }
    let parents: HashMap<&str, &str> = doc
        .widgets
        .iter()
        .map(|w| (w.element.id.as_str(), w.element.parent.as_str()))
        .collect();
    let gone = |id: &str| {
        let mut id = id;
        for _ in 0..parents.len() + 1 {
            if hidden.contains(id) {
                return true;
            }
            match parents.get(id) {
                Some(p) if !p.is_empty() => id = p,
                _ => return false,
            }
        }
        false
    };
    out.widgets.retain(|w| !gone(&w.element.id));
    out
}

/// Lays `doc` out on a scene `physical` pixels across, `scale_factor` of
/// them to a reference unit.
pub(super) fn lay_out(
    doc: &UiDocument,
    indices: &HashMap<String, usize>,
    physical: [f32; 2],
    scale_factor: f32,
) -> Scene {
    let mut screen = Screen::default();
    screen.load(doc);
    let viewport = Viewport {
        physical: physical.map(|n| n.round().max(1.) as u32),
        scale_factor: scale_factor.max(0.001),
    };
    let mut interface = screen.lay_out(viewport, [0.; 4]);
    let draws = screen.draw(&mut interface);
    let parents: HashMap<&str, &str> = doc
        .widgets
        .iter()
        .map(|w| (w.element.id.as_str(), w.element.parent.as_str()))
        .collect();
    let mut boxes: Vec<(usize, Boxed)> = interface
        .parts()
        .into_iter()
        .filter_map(|p| {
            let span = draws.spans.get(&p.widget.id)?;
            let index = *indices.get(&p.widget.id)?;
            let parent = parents
                .get(p.widget.id.as_str())
                .and_then(|id| indices.get(*id).copied());
            Some((
                span.range.start,
                Boxed {
                    index,
                    size: p.placed.size,
                    transform: p.placed.transform,
                    parent,
                },
            ))
        })
        .collect();
    // A parent opens its span before its children, so this is paint order.
    boxes.sort_by_key(|(start, b)| (*start, b.index));
    Scene {
        draws,
        boxes: boxes.into_iter().map(|(_, b)| b).collect(),
    }
}

/// How far a transform turns, in degrees.
pub(super) fn degrees(t: [f32; 6]) -> f32 {
    t[1].atan2(t[0]).to_degrees()
}

fn turned(t: [f32; 6]) -> bool {
    t[1].abs() > 1e-4 || t[2].abs() > 1e-4 || t[0] <= 0. || t[3] <= 0.
}

fn hsla([r, g, b, a]: Rgba) -> Hsla {
    gpui::Rgba { r, g, b, a }.into()
}

/// Where the scene puts a physical point, in window pixels.
#[derive(Clone, Copy)]
pub(super) struct Place {
    pub origin: Point<Pixels>,
    pub dpi: f32,
}

impl Place {
    pub fn point(self, [x, y]: [f32; 2]) -> Point<Pixels> {
        self.origin + point(px(x / self.dpi), px(y / self.dpi))
    }

    /// A point given from the top left of a box, before its turn.
    fn at(self, part: &Part, [x, y]: [f32; 2]) -> Point<Pixels> {
        let t = part.transform;
        let (u, v) = (x - part.size[0] / 2., y - part.size[1] / 2.);
        self.point([t[0] * u + t[2] * v + t[4], t[1] * u + t[3] * v + t[5]])
    }

    /// An unturned box's window rect.
    fn bounds(self, part: &Part) -> Bounds<Pixels> {
        let t = part.transform;
        let size = [part.size[0] * t[0], part.size[1] * t[3]];
        let [x, y] = [t[4] - size[0] / 2., t[5] - size[1] / 2.];
        Bounds::new(
            self.point([x, y]),
            gpui::size(px(size[0] / self.dpi), px(size[1] / self.dpi)),
        )
    }

    /// A box as the hit list records it: its unturned rect in the window,
    /// and the turn about its centre.
    pub fn hit(self, b: &Boxed) -> (Bounds<Pixels>, TransformationMatrix) {
        let centre = self.point([b.transform[4], b.transform[5]]);
        let scale = b.transform[0].hypot(b.transform[1]).max(1e-6);
        let size = gpui::size(
            px(b.size[0] * scale / self.dpi),
            px(b.size[1] * scale / self.dpi),
        );
        (
            Bounds::new(centre - point(size.width / 2., size.height / 2.), size),
            rotation::about(centre, degrees(b.transform)),
        )
    }
}

/// Registers the core's font with GPUI once.
fn register(cx: &App) {
    thread_local!(static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !DONE.get() {
        DONE.set(true);
        let _ = cx.text_system().add_fonts(vec![std::borrow::Cow::Borrowed(
            blockloom_ui::text::DEFAULT_FONT,
        )]);
    }
}

/// Paints a draw list into the window.
pub(super) fn paint(list: &DrawList, place: Place, window: &mut Window, cx: &mut App) {
    register(cx);
    let mut i = 0;
    while i < list.items.len() {
        i = paint_from(&list.items, i, place, window, cx);
    }
}

/// Paints from `i` until the clip it is in ends, and returns where to go on.
fn paint_from(
    items: &[Draw],
    mut i: usize,
    place: Place,
    window: &mut Window,
    cx: &mut App,
) -> usize {
    while let Some(item) = items.get(i) {
        i += 1;
        match item {
            Draw::Unclip => return i,
            Draw::Clip { rect, x, y } => {
                let [rx, ry, w, h] = *rect;
                let far = 1e7;
                let (rx, w) = if *x { (rx, w) } else { (-far, 2. * far) };
                let (ry, h) = if *y { (ry, h) } else { (-far, 2. * far) };
                let bounds = Bounds::new(
                    place.point([rx, ry]),
                    gpui::size(px(w / place.dpi), px(h / place.dpi)),
                );
                i = window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    paint_from(items, i, place, window, cx)
                });
            }
            Draw::Rect {
                at,
                color,
                radius,
                border,
                border_color,
                shadow,
                ..
            } => rect(
                place,
                at,
                hsla(*color),
                *radius,
                *border,
                hsla(*border_color),
                shadow.as_ref(),
                window,
            ),
            Draw::Image { at, tint, .. } => {
                // A stand-in until the stage loads images: the tinted box.
                let mut tint = hsla(*tint);
                tint.a *= 0.35;
                rect(place, at, tint, 0., 1., tint.opacity(1.), None, window)
            }
            Draw::Text {
                at,
                segments,
                looks,
                ..
            } => {
                for s in segments {
                    let look = looks.get(s.run);
                    let color = look.map_or(white(), |l| hsla(l.color));
                    let bold = look.is_some_and(|l| l.bold);
                    let italic = look.is_some_and(|l| l.italic);
                    words(place, at, s, color, bold, italic, window, cx);
                }
            }
        }
    }
    i
}

#[allow(clippy::too_many_arguments)]
fn rect(
    place: Place,
    at: &Part,
    color: Hsla,
    radius: f32,
    border: f32,
    border_color: Hsla,
    shadow: Option<&blockloom_ui::Shadow>,
    window: &mut Window,
) {
    if at.size[0] <= 0. || at.size[1] <= 0. {
        return;
    }
    let t = at.transform;
    let scale = t[0].hypot(t[1]);
    let radius = (radius * scale).min(at.size[0].min(at.size[1]) * scale / 2.) / place.dpi;
    let border = border * scale / place.dpi;
    if !turned(t) {
        let bounds = place.bounds(at);
        if let Some(s) = shadow {
            window.paint_drop_shadows(
                bounds,
                Corners::all(px(radius)),
                &[BoxShadow {
                    color: hsla(s.color),
                    offset: point(px(s.offset[0] / place.dpi), px(s.offset[1] / place.dpi)),
                    blur_radius: px(s.blur / place.dpi),
                    spread_radius: px(0.),
                    inset: false,
                }],
            );
        }
        window.paint_quad(quad(
            bounds,
            px(radius),
            color,
            px(border),
            border_color,
            BorderStyle::Solid,
        ));
        return;
    }
    // A turned box: the same rounded outline, every point through its turn.
    let [w, h] = at.size;
    let r = radius * place.dpi / scale.max(1e-6);
    let p = |x: f32, y: f32| place.at(at, [x, y]);
    for (mut path, color) in [
        (PathBuilder::fill(), color),
        (PathBuilder::stroke(px(border)), border_color),
    ] {
        if color.a <= 0. || (border <= 0. && color == border_color) {
            continue;
        }
        path.move_to(p(r, 0.));
        path.line_to(p(w - r, 0.));
        path.curve_to(p(w, r), p(w, 0.));
        path.line_to(p(w, h - r));
        path.curve_to(p(w - r, h), p(w, h));
        path.line_to(p(r, h));
        path.curve_to(p(0., h - r), p(0., h));
        path.line_to(p(0., r));
        path.curve_to(p(r, 0.), p(0., 0.));
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn words(
    place: Place,
    at: &Part,
    s: &blockloom_ui::Segment,
    color: Hsla,
    bold: bool,
    italic: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if s.text.trim().is_empty() {
        return;
    }
    let t = at.transform;
    let scale = t[0].hypot(t[1]);
    let size = s.size * scale / place.dpi;
    if size < 0.5 {
        return;
    }
    if turned(t) {
        // GPUI turns sprites but not glyph runs; draw the words as an SVG
        // turned the same way, as the stage did before.
        let start = place.at(at, [s.x, s.baseline]);
        let width = (s.advance * scale / place.dpi).max(size).ceil();
        let height = (size * 1.6).ceil();
        let text = rotation::escape(&s.text);
        let weight = if bold { "bold" } else { "normal" };
        let style = if italic { "italic" } else { "normal" };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}"><text x="0" y="{size}" font-family="{FAMILY}, monospace" font-weight="{weight}" font-style="{style}" font-size="{size}">{text}</text></svg>"#
        );
        let sprite = Bounds::new(
            start - point(px(0.), px(size)),
            gpui::size(px(width), px(height)),
        );
        let mut matrix = rotation::about(start, degrees(t));
        matrix.translation = matrix.translation.map(|n| n * window.scale_factor());
        let _ = window.paint_svg(
            sprite,
            svg.clone().into(),
            Some(svg.as_bytes()),
            matrix,
            color,
            cx,
        );
        return;
    }
    let font = Font {
        weight: if bold {
            FontWeight::BOLD
        } else {
            FontWeight::NORMAL
        },
        style: if italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..font(FAMILY)
    };
    let text: SharedString = s.text.clone().into();
    let line = window.text_system().shape_line(
        text.clone(),
        px(size),
        &[TextRun {
            len: text.len(),
            font,
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }],
        None,
    );
    let baseline = place.at(at, [s.x, s.baseline]);
    let origin = baseline - point(px(0.), line.ascent);
    let _ = line.paint(
        origin,
        line.ascent + line.descent,
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

/// The thin outline the stage draws round every widget, so an empty one
/// can still be found, and the selection outline over it.
pub(super) fn outline(place: Place, b: &Boxed, color: Hsla, width: f32, window: &mut Window) {
    let part = Part {
        size: b.size,
        transform: b.transform,
    };
    let scale = b.transform[0].hypot(b.transform[1]).max(1e-6);
    rect(
        place,
        &part,
        transparent_black(),
        0.,
        width * place.dpi / scale,
        color,
        None,
        window,
    );
}

#[cfg(test)]
mod tests {
    use super::{lay_out, shown};
    use blockloom_core::ui::{UiDocument, UiKind, UiWidget};
    use std::collections::{HashMap, HashSet};

    fn widget(id: &str, parent: &str, kind: UiKind) -> UiWidget {
        let mut w = UiWidget::default();
        w.element.id = id.into();
        w.element.parent = parent.into();
        w.element.kind = kind;
        w.element.size = [200., 80.];
        w.element.offset = [40., 30.];
        w
    }

    fn doc() -> (UiDocument, HashMap<String, usize>) {
        let mut doc = UiDocument {
            reference_size: [800., 600.],
            widgets: vec![
                widget("panel", "", UiKind::Panel),
                widget("label", "panel", UiKind::Label),
                widget("button", "", UiKind::Button),
            ],
            ..Default::default()
        };
        doc.widgets[1].element.content = "Hello".into();
        doc.widgets[2].element.offset = [400., 300.];
        let indices = doc
            .widgets
            .iter()
            .enumerate()
            .map(|(i, w)| (w.element.id.clone(), i))
            .collect();
        (doc, indices)
    }

    #[test]
    fn hiding_a_widget_hides_what_is_inside_it() {
        let (doc, _) = doc();
        let hidden = HashSet::from(["panel".to_string()]);
        let ids: Vec<_> = shown(&doc, &hidden)
            .widgets
            .into_iter()
            .map(|w| w.element.id)
            .collect();
        assert_eq!(ids, ["button"]);
    }

    #[test]
    fn the_scene_scales_with_the_zoom_and_keeps_paint_order() {
        let (doc, indices) = doc();
        let one = lay_out(&doc, &indices, [800., 600.], 1.);
        let two = lay_out(&doc, &indices, [1600., 1200.], 2.);
        let order: Vec<_> = one.boxes.iter().map(|b| b.index).collect();
        assert_eq!(order, [0, 1, 2]);
        assert_eq!(one.boxes[1].parent, Some(0));
        for (a, b) in one.boxes.iter().zip(&two.boxes) {
            assert_eq!(a.size.map(|n| n * 2.), b.size);
            assert!((a.transform[4] * 2. - b.transform[4]).abs() < 1.01);
            assert!((a.transform[5] * 2. - b.transform[5]).abs() < 1.01);
        }
        // The button sits where the stage always put a free widget: its
        // anchor's share of the screen, plus its offset, less that share of
        // its own size. Physical pixels at twice the reference size.
        let w = &doc.widgets[2];
        let [ax, ay] = super::super::resize::anchor(w);
        let centre = [
            ax * 800. + 400. - ax * 200. + 100.,
            ay * 600. + 300. - ay * 80. + 40.,
        ];
        let button = &two.boxes[2];
        assert!(
            (button.transform[4] - centre[0] * 2.).abs() < 2.
                && (button.transform[5] - centre[1] * 2.).abs() < 2.,
            "{:?} vs {centre:?}",
            button.transform
        );
        assert!(!one.draws.items.is_empty());
    }

    #[test]
    fn a_turned_widget_reports_its_turn() {
        let (mut doc, indices) = doc();
        doc.widgets[2].fx.rotation = 30.;
        let scene = lay_out(&doc, &indices, [800., 600.], 1.);
        let turn = super::degrees(scene.boxes[2].transform);
        assert!((turn - 30.).abs() < 0.01, "{turn}");
    }
}
