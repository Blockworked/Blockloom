//! A node's box rules in logical pixels, and their Taffy form at a scale.
//! The conversion follows `bevy_ui`'s so both lay a screen out the same.

use taffy::style_helpers;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Val {
    #[default]
    Auto,
    Px(f32),
    Percent(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Edges {
    pub left: Val,
    pub top: Val,
    pub right: Val,
    pub bottom: Val,
}

impl Edges {
    pub fn all(v: Val) -> Self {
        Self {
            left: v,
            top: v,
            right: v,
            bottom: v,
        }
    }

    pub fn px([left, top, right, bottom]: [f32; 4]) -> Self {
        Self {
            left: Val::Px(left),
            top: Val::Px(top),
            right: Val::Px(right),
            bottom: Val::Px(bottom),
        }
    }

    fn zero() -> Self {
        Self::all(Val::Px(0.))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Display {
    #[default]
    Flex,
    Grid,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Default,
    Start,
    End,
    FlexStart,
    Center,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Justify {
    #[default]
    Default,
    FlexStart,
    Center,
}

/// The subset of a Bevy `Node` the interface uses, with Bevy's defaults.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub display: Display,
    pub absolute: bool,
    pub column: bool,
    pub wrap: bool,
    pub scroll_y: bool,
    pub left: Val,
    pub top: Val,
    pub width: Val,
    pub height: Val,
    pub min_width: Val,
    pub min_height: Val,
    pub max_width: Val,
    pub max_height: Val,
    pub margin: Edges,
    pub padding: Edges,
    pub border: Edges,
    pub row_gap: Val,
    pub column_gap: Val,
    pub grow: f32,
    pub shrink: f32,
    pub align_items: Align,
    pub justify_content: Justify,
    /// Equal flexible columns, for a grid.
    pub columns: u16,
}

impl Default for Node {
    fn default() -> Self {
        Self {
            display: Display::Flex,
            absolute: false,
            column: false,
            wrap: false,
            scroll_y: false,
            left: Val::Auto,
            top: Val::Auto,
            width: Val::Auto,
            height: Val::Auto,
            min_width: Val::Auto,
            min_height: Val::Auto,
            max_width: Val::Auto,
            max_height: Val::Auto,
            margin: Edges::zero(),
            padding: Edges::zero(),
            border: Edges::zero(),
            row_gap: Val::Px(0.),
            column_gap: Val::Px(0.),
            grow: 0.,
            shrink: 1.,
            align_items: Align::Default,
            justify_content: Justify::Default,
            columns: 0,
        }
    }
}

fn lpa(v: Val, scale: f32) -> taffy::LengthPercentageAuto {
    match v {
        Val::Auto => style_helpers::auto(),
        Val::Percent(p) => style_helpers::percent(p / 100.),
        Val::Px(n) => style_helpers::length(scale * n),
    }
}

fn lp(v: Val, scale: f32) -> taffy::LengthPercentage {
    match v {
        Val::Auto => style_helpers::length(0.),
        Val::Percent(p) => style_helpers::percent(p / 100.),
        Val::Px(n) => style_helpers::length(scale * n),
    }
}

/// A border is snapped to whole physical pixels, at least one.
fn border(v: Val, scale: f32) -> taffy::LengthPercentage {
    match v {
        Val::Px(n) if n * scale > 0. => style_helpers::length((n * scale).floor().max(1.)),
        _ => lp(v, scale),
    }
}

fn rect<T>(e: Edges, f: impl Fn(Val) -> T) -> taffy::Rect<T> {
    taffy::Rect {
        left: f(e.left),
        right: f(e.right),
        top: f(e.top),
        bottom: f(e.bottom),
    }
}

fn align(a: Align) -> Option<taffy::AlignItems> {
    match a {
        Align::Default => None,
        Align::Start => Some(taffy::AlignItems::START),
        Align::End => Some(taffy::AlignItems::END),
        Align::FlexStart => Some(taffy::AlignItems::FLEX_START),
        Align::Center => Some(taffy::AlignItems::CENTER),
        Align::Stretch => Some(taffy::AlignItems::STRETCH),
    }
}

impl Node {
    pub fn to_taffy(&self, scale: f32) -> taffy::Style {
        let overflow_y = if self.scroll_y {
            taffy::Overflow::Scroll
        } else {
            taffy::Overflow::Visible
        };
        taffy::Style {
            display: match self.display {
                Display::Flex => taffy::Display::Flex,
                Display::Grid => taffy::Display::Grid,
                Display::None => taffy::Display::None,
            },
            box_sizing: taffy::BoxSizing::BorderBox,
            overflow: taffy::Point {
                x: taffy::Overflow::Visible,
                y: overflow_y,
            },
            scrollbar_width: 0.,
            position: if self.absolute {
                taffy::Position::Absolute
            } else {
                taffy::Position::Relative
            },
            flex_direction: if self.column {
                taffy::FlexDirection::Column
            } else {
                taffy::FlexDirection::Row
            },
            flex_wrap: if self.wrap {
                taffy::FlexWrap::Wrap
            } else {
                taffy::FlexWrap::NoWrap
            },
            align_items: align(self.align_items),
            justify_content: match self.justify_content {
                Justify::Default => None,
                Justify::FlexStart => Some(taffy::JustifyContent::FLEX_START),
                Justify::Center => Some(taffy::JustifyContent::CENTER),
            },
            inset: taffy::Rect {
                left: lpa(self.left, scale),
                right: style_helpers::auto(),
                top: lpa(self.top, scale),
                bottom: style_helpers::auto(),
            },
            margin: rect(self.margin, |v| lpa(v, scale)),
            padding: rect(self.padding, |v| lp(v, scale)),
            border: rect(self.border, |v| border(v, scale)),
            flex_grow: self.grow,
            flex_shrink: self.shrink,
            flex_basis: taffy::Dimension::auto(),
            size: taffy::Size {
                width: lpa(self.width, scale).into(),
                height: lpa(self.height, scale).into(),
            },
            min_size: taffy::Size {
                width: lpa(self.min_width, scale),
                height: lpa(self.min_height, scale),
            },
            max_size: taffy::Size {
                width: lpa(self.max_width, scale),
                height: lpa(self.max_height, scale),
            },
            gap: taffy::Size {
                width: lp(self.column_gap, scale),
                height: lp(self.row_gap, scale),
            },
            grid_template_columns: if self.columns > 0 {
                let track = style_helpers::minmax(style_helpers::length(0.), style_helpers::fr(1.));
                if self.columns == 1 {
                    vec![taffy::GridTemplateComponent::Single(track)]
                } else {
                    vec![style_helpers::repeat(self.columns, vec![track])]
                }
            } else {
                Vec::new()
            },
            ..Default::default()
        }
    }
}
