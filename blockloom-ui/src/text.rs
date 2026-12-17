//! Shapes and measures words with Parley the way the player does, so a
//! label wraps on the same word on every target.

use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontStyle, FontWeight, FontWidth,
    LayoutContext, LineHeight, StyleProperty, WordBreak,
};
use std::sync::Arc;
use taffy::{AvailableSpace, MaybeMath, MaybeResolve, ResolveOrZero};

/// The font every widget falls back to, the one the player embeds.
pub const DEFAULT_FONT: &[u8] = include_bytes!("FiraMono-subset.ttf");
const DEFAULT_ALIAS: &str = "blockloom:default";

/// One stretch of words in one look.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

/// Words that share a line and a look, placed in physical pixels from the
/// top left of their text box.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    pub text: String,
    /// Which of the block's runs they come from.
    pub run: usize,
    pub line: usize,
    pub x: f32,
    pub baseline: f32,
    pub size: f32,
    pub advance: f32,
}

/// The font database and shaping scratch every text block shares.
pub struct Fonts {
    pub(crate) font: FontContext,
    pub(crate) layout: LayoutContext<u32>,
}

impl Default for Fonts {
    fn default() -> Self {
        let mut font = FontContext::new();
        let blob = parley::fontique::Blob::new(Arc::new(DEFAULT_FONT.to_vec()));
        font.collection.register_fonts(blob.clone(), None);
        font.collection.register_fonts(
            blob,
            Some(parley::fontique::FontInfoOverride {
                family_name: Some(DEFAULT_ALIAS),
                ..Default::default()
            }),
        );
        Self {
            font,
            layout: LayoutContext::new(),
        }
    }
}

/// A shaped text block, with the widths it takes unwrapped and wrapped as
/// tightly as it can be.
pub struct Block {
    pub(crate) layout: parley::Layout<u32>,
    text: String,
    pub(crate) min: [f32; 2],
    pub(crate) max: [f32; 2],
    sizes: Vec<(u32, [f32; 2])>,
    lines: Option<(u32, usize)>,
}

fn dimensions(layout: &parley::Layout<u32>) -> [f32; 2] {
    let (w, h) = (layout.full_width(), layout.height());
    if w.is_finite() && h.is_finite() {
        [w.ceil(), h.ceil()]
    } else {
        [0., 0.]
    }
}

impl Block {
    pub fn new(fonts: &mut Fonts, runs: &[Run], scale: f32) -> Self {
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        let mut builder = fonts
            .layout
            .ranged_builder(&mut fonts.font, &text, scale, true);
        builder.push_default(StyleProperty::WordBreak(WordBreak::Normal));
        let mut start = 0;
        for (index, run) in runs.iter().enumerate() {
            let range = start..start + run.text.len();
            start = range.end;
            if range.is_empty() || run.size <= 0. {
                continue;
            }
            builder.push(
                StyleProperty::FontFamily(FontFamily::named(DEFAULT_ALIAS)),
                range.clone(),
            );
            builder.push(StyleProperty::Brush(index as u32), range.clone());
            builder.push(StyleProperty::FontSize(run.size), range.clone());
            builder.push(
                StyleProperty::LineHeight(LineHeight::FontSizeRelative(1.2)),
                range.clone(),
            );
            builder.push(StyleProperty::LetterSpacing(0.), range.clone());
            builder.push(
                StyleProperty::FontWeight(if run.bold {
                    FontWeight::BOLD
                } else {
                    FontWeight::NORMAL
                }),
                range.clone(),
            );
            builder.push(StyleProperty::FontWidth(FontWidth::NORMAL), range.clone());
            builder.push(
                StyleProperty::FontStyle(if run.italic {
                    FontStyle::Italic
                } else {
                    FontStyle::Normal
                }),
                range,
            );
        }
        let mut layout = parley::Layout::new();
        builder.build_into(&mut layout, &text);
        layout.break_all_lines(Some(0.));
        layout.align(Alignment::Left, AlignmentOptions::default());
        let min = dimensions(&layout);
        layout.break_all_lines(None);
        layout.align(Alignment::Left, AlignmentOptions::default());
        let max = dimensions(&layout);
        Self {
            layout,
            text,
            min,
            max,
            sizes: Vec::new(),
            lines: None,
        }
    }

    /// Taffy asks the same widths over and over; breaking lines is the cost.
    fn size_at(&mut self, width: f32) -> [f32; 2] {
        // Room for the unbroken text breaks nowhere, as `max` already did.
        if width >= self.max[0] {
            return self.max;
        }
        let key = width.to_bits();
        if let Some(&(_, size)) = self.sizes.iter().find(|(k, _)| *k == key) {
            return size;
        }
        self.layout.break_all_lines(Some(width));
        self.layout
            .align(Alignment::Start, AlignmentOptions::default());
        let size = dimensions(&self.layout);
        if self.sizes.len() == 4 {
            self.sizes.remove(0);
        }
        self.sizes.push((key, size));
        size
    }

    /// How many lines the block takes at a content width in physical pixels.
    pub fn lines_at(&mut self, width: f32) -> usize {
        let key = width.to_bits();
        if let Some((k, lines)) = self.lines
            && k == key
        {
            return lines;
        }
        self.layout.break_all_lines(Some(width));
        let lines = self.layout.len();
        self.lines = Some((key, lines));
        lines
    }

    /// The words as they sit at a content width in physical pixels: one
    /// segment per run of one look on one line, placed from the box's top
    /// left corner.
    pub fn segments(&mut self, width: f32) -> Vec<Segment> {
        self.layout.break_all_lines(Some(width));
        self.layout
            .align(Alignment::Start, AlignmentOptions::default());
        self.lines = Some((width.to_bits(), self.layout.len()));
        let mut out = Vec::new();
        for (line, l) in self.layout.lines().enumerate() {
            for item in l.items() {
                let parley::PositionedLayoutItem::GlyphRun(glyphs) = item else {
                    continue;
                };
                let range = glyphs.run().text_range();
                let text = self.text.get(range).unwrap_or_default();
                if text.trim().is_empty() {
                    continue;
                }
                out.push(Segment {
                    text: text.trim_end_matches(['\n', '\r']).to_string(),
                    run: glyphs.style().brush as usize,
                    line,
                    x: glyphs.offset(),
                    baseline: glyphs.baseline(),
                    size: glyphs.run().font_size(),
                    advance: glyphs.advance(),
                });
            }
        }
        out
    }

    /// The text block's answer to Taffy, as `bevy_ui`'s text measure gives it.
    pub fn measure(
        &mut self,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<AvailableSpace>,
        style: &taffy::Style,
    ) -> taffy::Size<f32> {
        let mut width = axis(
            known.width,
            available.width,
            style.min_size.width,
            style.size.width,
            style.max_size.width,
        );
        let height = axis(
            known.height,
            available.height,
            style.min_size.height,
            style.size.height,
            style.max_size.height,
        );
        if style.box_sizing == taffy::BoxSizing::BorderBox {
            let context = taffy::Size {
                width: width.effective,
                height: height.effective,
            };
            let calc = |_, _| 0.;
            let padding = style.padding.resolve_or_zero(context, calc);
            let border = style.border.resolve_or_zero(context, calc);
            let inset = padding.left + padding.right + border.left + border.right;
            width.min = width.min.map(|v| (v - inset).max(0.));
            width.max = width.max.map(|v| (v - inset).max(0.));
            width.effective = width.effective.map(|v| (v - inset).max(0.));
        }
        let x = width
            .effective
            .unwrap_or(match available.width {
                AvailableSpace::Definite(x) => x.max(self.min[0]).min(self.max[0]),
                AvailableSpace::MinContent => self.min[0],
                AvailableSpace::MaxContent => self.max[0],
            })
            .maybe_clamp(width.min, width.max);
        let size = match height.effective {
            Some(y) => [x, y],
            None if width.effective.is_some() || available.width.is_definite() => self.size_at(x),
            None => match available.width {
                AvailableSpace::MinContent => [x, self.min[1]],
                _ => [x, self.max[1]],
            },
        };
        taffy::Size {
            width: size[0].maybe_clamp(width.min, width.max).ceil(),
            height: size[1].maybe_clamp(height.min, height.max).ceil(),
        }
    }
}

struct Axis {
    min: Option<f32>,
    max: Option<f32>,
    effective: Option<f32>,
}

fn axis(
    known: Option<f32>,
    available: AvailableSpace,
    min: taffy::LengthPercentageAuto,
    size: taffy::Dimension,
    max: taffy::LengthPercentageAuto,
) -> Axis {
    let calc = |_, _| 0.;
    let room = available.into_option();
    let min = min.maybe_resolve(room, calc);
    let preferred = size.maybe_resolve(room, calc);
    let max = max.maybe_resolve(room, calc);
    Axis {
        min,
        max,
        effective: known.or(preferred.or(min).maybe_clamp(min, max)),
    }
}
