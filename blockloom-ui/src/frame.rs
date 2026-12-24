//! The draw list: everything a laid-out screen paints, back to front, in
//! physical pixels, with no renderer attached. The desktop player, the
//! designer's canvas and Loom each walk the same list, so a style reaches
//! every target the same way. The rules follow the player's `draw_ui`.

use crate::layout::{Interface, Part, Parts};
use crate::paint::{Rgba, color};
use crate::text::Segment;
use crate::tree::Screen;
use crate::widget::{Inner, TRACK_HEIGHT};
use blockloom_core::ui::{UiImageFit, UiKind, UiPaint};
use std::collections::HashMap;

pub const CORNER_RADIUS: f32 = 8.;

/// A soft shadow under a box: its color, offset and blur in physical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Shadow {
    pub color: Rgba,
    pub offset: [f32; 2],
    pub blur: f32,
}

/// One look of words: what each of a text's runs is drawn in.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub color: Rgba,
    pub bold: bool,
    pub italic: bool,
}

/// One thing to paint.
#[derive(Debug, Clone, PartialEq)]
pub enum Draw {
    /// A rounded box, with an optional border and shadow. `radius` and
    /// `border` are physical pixels.
    Rect {
        id: String,
        at: Part,
        color: Rgba,
        radius: f32,
        border: f32,
        border_color: Rgba,
        shadow: Option<Shadow>,
    },
    /// An image file filling its box the way its fit says, tinted.
    Image {
        id: String,
        at: Part,
        path: String,
        fit: Option<UiImageFit>,
        tint: Rgba,
    },
    /// Positioned words. Segment `run` indexes `looks`; `fonts` are the
    /// families or files the style asks for, before the built-in one.
    Text {
        id: String,
        at: Part,
        segments: Vec<Segment>,
        looks: Vec<Look>,
        fonts: Vec<String>,
    },
    /// Everything until the matching `Unclip` is cut to `rect` (physical
    /// `[x, y, width, height]`), on the axes marked.
    Clip {
        rect: [f32; 4],
        x: bool,
        y: bool,
    },
    Unclip,
}

/// Where one widget's draws sit in a list: its whole subtree, and its own
/// box's rect if it paints one.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub range: std::ops::Range<usize>,
    pub own: Option<usize>,
    /// Its box centre on screen, physical pixels.
    pub centre: [f32; 2],
}

/// A screen's paint, back to front.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DrawList {
    pub scale_factor: f32,
    pub items: Vec<Draw>,
    pub spans: HashMap<String, Span>,
}

impl DrawList {
    /// The draws for one widget, for tests and inspectors.
    pub fn of<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Draw> + 'a {
        self.items.iter().filter(move |d| match d {
            Draw::Rect { id: i, .. } | Draw::Image { id: i, .. } | Draw::Text { id: i, .. } => {
                i == id
            }
            _ => false,
        })
    }
}

fn faded([r, g, b, a]: Rgba, opacity: f32) -> Rgba {
    [r, g, b, a * opacity.clamp(0., 1.)]
}

fn hex_or(value: &Option<String>, fallback: Rgba) -> Rgba {
    value.as_deref().map_or(fallback, color)
}

/// Where a bar stands between its ends, as a fraction.
fn fraction(range: [f32; 2], value: f64) -> f32 {
    let [low, high] = range;
    let span = high - low;
    if span.abs() < f32::EPSILON {
        return 0.;
    }
    ((value as f32 - low) / span).clamp(0., 1.)
}

fn mul(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

/// A box `size` whose centre sits `centre` from its parent's centre, turned
/// by `angle` radians, under the parent's transform.
fn inside(parent: [f32; 6], centre: [f32; 2], size: [f32; 2], angle: f32) -> Part {
    let (s, c) = angle.sin_cos();
    Part {
        size,
        transform: mul(parent, [c, s, -s, c, centre[0], centre[1]]),
    }
}

struct Painter<'a> {
    screen: &'a Screen,
    parts: HashMap<&'a str, &'a Parts>,
    sf: f32,
    focused: &'a str,
    out: Vec<Draw>,
    spans: HashMap<String, Span>,
}

impl Painter<'_> {
    fn visit(&mut self, id: &str) {
        let Some(parts) = self.parts.get(id).copied() else {
            return;
        };
        let Some(node) = self.screen.get(id) else {
            return;
        };
        if !node.on() {
            return;
        }
        let start = self.out.len();
        self.widget(id, parts);
        let own = self.out[start..]
            .first()
            .filter(|d| matches!(d, Draw::Rect { at, .. } if at.size == parts.placed.size))
            .map(|_| start);
        let clip = node.kind.scrollable() && parts.placed.size[0] > 0.;
        if clip {
            let border = parts.widget.border * self.sf;
            let [x, y, w, h] = parts.placed.rect.map(|v| v * self.sf);
            self.out.push(Draw::Clip {
                rect: [
                    x + border,
                    y + border,
                    (w - 2. * border).max(0.),
                    (h - 2. * border).max(0.),
                ],
                x: false,
                y: true,
            });
        }
        for child in &parts.children {
            self.visit(child);
        }
        if clip {
            self.out.push(Draw::Unclip);
        }
        self.spans.insert(
            id.to_string(),
            Span {
                range: start..self.out.len(),
                own,
                centre: [parts.placed.transform[4], parts.placed.transform[5]],
            },
        );
    }

    fn widget(&mut self, id: &str, parts: &Parts) {
        let screen = self.screen;
        let node = screen.get(id).unwrap();
        let paint = screen.paint(node);
        let theme = screen.theme_of(node);
        let palette = screen.palette();
        let fade = screen.opacity_of(id);
        let sf = self.sf;
        let at = Part {
            size: parts.placed.size,
            transform: parts.placed.transform,
        };
        let sized = at.size[0] > 0. && at.size[1] > 0.;
        let background = faded(
            hex_or(
                &paint.background,
                palette.background(theme, node.kind, id == self.focused),
            ),
            fade,
        );
        let border = paint.border_width.unwrap_or(0.).max(0.) * sf;
        let border_color = faded(hex_or(&paint.border_color, [0.; 4]), fade);
        let shadow = paint.shadow.as_deref().map(|hex| Shadow {
            color: faded(color(hex), fade),
            offset: [2. * sf, 3. * sf],
            blur: 8. * sf,
        });
        if sized
            && (background[3] > 0. || (border > 0. && border_color[3] > 0.) || shadow.is_some())
        {
            self.out.push(Draw::Rect {
                id: id.into(),
                at: at.clone(),
                color: background,
                radius: paint.radius.unwrap_or(CORNER_RADIUS) * sf,
                border,
                border_color,
                shadow,
            });
        }
        let picture = paint.image.as_deref().unwrap_or(&node.spec.content).trim();
        match node.kind {
            UiKind::Image if sized && !picture.is_empty() => {
                self.out.push(Draw::Image {
                    id: id.into(),
                    at,
                    path: picture.into(),
                    fit: paint.image_fit,
                    tint: faded([1.; 4], fade),
                });
            }
            UiKind::Slider | UiKind::Progress | UiKind::Scrollbar => {
                // The track and fill keep the look the widget was made with.
                let normal = &node.styles.normal;
                let track = faded(hex_or(&normal.background, palette.track(theme)), fade);
                let fill = faded(hex_or(&normal.text_color, palette.accent(theme)), fade);
                if let Some(track_at) = &parts.inner {
                    let radius = TRACK_HEIGHT / 2. * sf;
                    self.out.push(Draw::Rect {
                        id: id.into(),
                        at: track_at.clone(),
                        color: track,
                        radius,
                        border: 0.,
                        border_color: [0.; 4],
                        shadow: None,
                    });
                    let share = fraction(node.range, node.value.as_number().unwrap_or(0.));
                    let width = (track_at.size[0] * share).round();
                    if width > 0. {
                        self.out.push(Draw::Rect {
                            id: id.into(),
                            at: inside(
                                track_at.transform,
                                [(width - track_at.size[0]) / 2., 0.],
                                [width, track_at.size[1]],
                                0.,
                            ),
                            color: fill,
                            radius,
                            border: 0.,
                            border_color: [0.; 4],
                            shadow: None,
                        });
                    }
                }
            }
            UiKind::RadialProgress if sized => {
                let fill = hex_or(&node.styles.normal.text_color, palette.accent(theme));
                let share = fraction(node.range, node.value.as_number().unwrap_or(0.));
                let [w, h] = at.size;
                for i in 0..64 {
                    if (i + 1) as f32 / 64. > share {
                        break;
                    }
                    let angle = i as f32 * std::f32::consts::TAU / 64.;
                    let size = [0.04 * w, 0.12 * h];
                    let left = (0.48 + angle.sin() * 0.40) * w;
                    let top = (0.48 - angle.cos() * 0.40) * h;
                    self.out.push(Draw::Rect {
                        id: id.into(),
                        at: inside(
                            at.transform,
                            [left + size[0] / 2. - w / 2., top + size[1] / 2. - h / 2.],
                            size,
                            angle,
                        ),
                        color: faded(fill, fade),
                        radius: 0.,
                        border: 0.,
                        border_color: [0.; 4],
                        shadow: None,
                    });
                }
            }
            UiKind::Toggle => {
                if let Some(lamp) = &parts.inner {
                    let on = node.value.as_bool();
                    let lit = if on {
                        hex_or(&paint.border_color, palette.toggle(theme, true))
                    } else {
                        palette.toggle(theme, false)
                    };
                    self.out.push(Draw::Rect {
                        id: id.into(),
                        at: lamp.clone(),
                        color: faded(lit, fade),
                        radius: 4. * sf,
                        border: 0.,
                        border_color: [0.; 4],
                        shadow: None,
                    });
                }
            }
            _ => {}
        }
        if let Some((text_at, segments)) = &parts.text
            && !segments.is_empty()
        {
            self.out.push(Draw::Text {
                id: id.into(),
                at: text_at.clone(),
                segments: segments.clone(),
                looks: looks(
                    parts.widget.inner() == Inner::Rich,
                    &parts.widget.text,
                    &paint,
                    fade,
                    || palette.text(theme),
                ),
                fonts: paint.fonts.clone(),
            });
        }
    }
}

fn looks(
    rich: bool,
    text: &str,
    paint: &UiPaint,
    fade: f32,
    theme_text: impl Fn() -> Rgba,
) -> Vec<Look> {
    let base = hex_or(&paint.text_color, theme_text());
    if !rich {
        return vec![Look {
            color: faded(base, fade),
            bold: false,
            italic: false,
        }];
    }
    blockloom_core::ui::rich_text(text)
        .into_iter()
        .map(|run| Look {
            color: faded(hex_or(&run.color, base), fade),
            bold: run.bold,
            italic: run.italic,
        })
        .collect()
}

impl Screen {
    /// What the laid-out screen paints, back to front: each widget's box,
    /// then what it draws inside, then its children, a scrolling list's
    /// children cut to its box.
    pub fn draw(&self, interface: &mut Interface) -> DrawList {
        let sf = interface.scale_factor();
        let all = interface.parts();
        let mut painter = Painter {
            screen: self,
            parts: all.iter().map(|p| (p.widget.id.as_str(), p)).collect(),
            sf,
            focused: self.focus().unwrap_or_default(),
            out: Vec::new(),
            spans: HashMap::new(),
        };
        let roots: Vec<&str> = all
            .iter()
            .filter(|p| !painter.parts.contains_key(p.widget.parent.as_str()))
            .map(|p| p.widget.id.as_str())
            .collect();
        for id in roots {
            painter.visit(id);
        }
        DrawList {
            scale_factor: sf,
            items: painter.out,
            spans: painter.spans,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_is_as_full_as_its_value() {
        assert_eq!(fraction([0., 100.], 25.), 0.25);
        assert_eq!(fraction([0., 100.], 250.), 1.);
        assert_eq!(fraction([5., 5.], 5.), 0.);
    }

    #[test]
    fn a_turned_child_sits_about_its_own_centre() {
        let part = inside([1., 0., 0., 1., 100., 50.], [10., 0.], [4., 2.], 0.);
        assert_eq!(part.transform[4..], [110., 50.]);
    }
}
