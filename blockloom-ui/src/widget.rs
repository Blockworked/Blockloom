//! One widget as the core lays it out, and the box rules the player gives it.

use crate::style::{Align, Display, Edges, Justify, Node, Val};
use blockloom_core::ui::{UiAlign, UiAnchor, UiKind, UiLayout, UiLength};

pub const PANEL_GAP: f32 = 8.;
pub const PANEL_PADDING: f32 = 12.;
pub const WIDGET_PADDING: f32 = 8.;
pub const TRACK_HEIGHT: f32 = 10.;
pub const KNOB: f32 = 18.;
pub const TEXT_SIZE: f32 = 16.;

/// A widget with its properties already resolved: what a `show` asked for,
/// what `set` blocks wrote over it and the words it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Widget {
    pub id: String,
    /// The widget this one flows inside, or empty for the screen.
    pub parent: String,
    pub kind: UiKind,
    pub anchor: UiAnchor,
    pub offset: [f32; 2],
    pub size: [f32; 2],
    pub layout: Option<UiLayout>,
    /// Sizes a `set` block wrote, over the authored ones.
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub padding: Option<f32>,
    pub border: f32,
    /// Its own visibility, before any parent's.
    pub shown: bool,
    /// A visual nudge and turn, in logical pixels and degrees.
    pub shift: [f32; 2],
    pub rotation: f32,
    pub text: String,
    pub text_size: f32,
    /// How far a scrolling list's content is moved up, in logical pixels.
    pub scroll: f32,
}

impl Default for Widget {
    fn default() -> Self {
        Self {
            id: String::new(),
            parent: String::new(),
            kind: UiKind::Panel,
            anchor: UiAnchor::Center,
            offset: [0.; 2],
            size: [0.; 2],
            layout: None,
            width: None,
            height: None,
            padding: None,
            border: 0.,
            shown: true,
            shift: [0.; 2],
            rotation: 0.,
            text: String::new(),
            text_size: TEXT_SIZE,
            scroll: 0.,
        }
    }
}

/// What sits inside a widget's own box besides its child widgets.
#[derive(Debug, Clone, PartialEq)]
pub enum Inner {
    None,
    Text,
    Rich,
    /// A slider's track.
    Track,
    /// A toggle's lamp and caption.
    Lamp,
}

impl Widget {
    pub fn inner(&self) -> Inner {
        match self.kind {
            UiKind::Image
            | UiKind::RadialProgress
            | UiKind::Spacer
            | UiKind::Canvas
            | UiKind::VerticalBox
            | UiKind::HorizontalBox
            | UiKind::Grid
            | UiKind::WrapBox
            | UiKind::SizeBox
            | UiKind::ListView
            | UiKind::Tabs => Inner::None,
            UiKind::Slider | UiKind::Progress | UiKind::Scrollbar => Inner::Track,
            UiKind::Toggle => Inner::Lamp,
            UiKind::Panel | UiKind::List if self.text.trim().is_empty() => Inner::None,
            UiKind::RichText => Inner::Rich,
            _ => Inner::Text,
        }
    }

    /// Whether the widget hangs off its frame by its anchor rather than
    /// flowing: a top-level one, or one inside a canvas.
    pub fn anchored(&self, in_canvas: bool) -> bool {
        self.parent.is_empty() || in_canvas
    }

    /// The fractions of its own size a hanging widget takes back off, or
    /// none for a pinned or flowing one.
    pub fn self_shift(&self, in_canvas: bool) -> Option<[f32; 2]> {
        let pinned = self.layout.as_ref().is_some_and(|l| l.absolute);
        (self.anchored(in_canvas) && !pinned).then(|| {
            let [fx, fy] = self.anchor.fractions();
            [-fx, -fy]
        })
    }

    /// The node the widget is laid out with. `parent` is the kind of the
    /// widget it sits in.
    pub fn node(&self, parent: Option<UiKind>) -> Node {
        let canvas = parent == Some(UiKind::Canvas);
        let mut node = base(self, !self.parent.is_empty() && !canvas);
        if self.kind == UiKind::Spacer {
            node.shrink = 0.;
        }
        if let Some(layout) = &self.layout {
            let length = |v| match v {
                UiLength::Auto => Val::Auto,
                UiLength::Px(n) => Val::Px(f32::max(n, 0.)),
                UiLength::Percent(n) => Val::Percent(f32::max(n, 0.)),
            };
            if layout.width != UiLength::Auto {
                node.width = length(layout.width);
            }
            if layout.height != UiLength::Auto {
                node.height = length(layout.height);
            }
            node.min_width = Val::Px(layout.min_size[0].max(0.));
            node.min_height = Val::Px(layout.min_size[1].max(0.));
            if layout.max_size[0] > 0. {
                node.max_width = Val::Px(layout.max_size[0]);
            }
            if layout.max_size[1] > 0. {
                node.max_height = Val::Px(layout.max_size[1]);
            }
            node.padding = Edges::px(layout.padding);
            let mut margin = layout.margin;
            if self.anchored(canvas) && !layout.absolute {
                margin[0] += self.offset[0];
                margin[1] += self.offset[1];
            }
            node.margin = Edges::px(margin);
            node.row_gap = Val::Px(layout.gap);
            node.column_gap = Val::Px(layout.gap);
            node.grow = layout.grow.max(0.);
            node.align_items = match layout.align {
                UiAlign::Stretch => Align::Stretch,
                UiAlign::Start => Align::Start,
                UiAlign::Center => Align::Center,
                UiAlign::End => Align::End,
            };
            if self.kind == UiKind::Grid {
                node.columns = layout.columns.clamp(1, 256);
            }
            if layout.absolute {
                node.absolute = true;
                node.left = Val::Px(self.offset[0]);
                node.top = Val::Px(self.offset[1]);
            }
        }
        if let Some(width) = self.width {
            node.width = Val::Px(width);
        }
        if let Some(height) = self.height {
            node.height = Val::Px(height);
        }
        if let Some(padding) = self.padding {
            node.padding = Edges::all(Val::Px(padding));
        }
        let [dx, dy] = self.shift;
        if dx != 0. || dy != 0. {
            if node.absolute {
                if let (Val::Px(x), Val::Px(y)) = (node.left, node.top) {
                    node.left = Val::Px(x + dx);
                    node.top = Val::Px(y + dy);
                } else if let (Val::Px(x), Val::Px(y)) = (node.margin.left, node.margin.top) {
                    node.margin.left = Val::Px(x + dx);
                    node.margin.top = Val::Px(y + dy);
                }
            } else {
                node.left = Val::Px(dx);
                node.top = Val::Px(dy);
            }
        }
        if !self.shown {
            node.display = Display::None;
        }
        // In a row, a widget nobody sized is as wide as its content.
        if matches!(
            parent,
            Some(UiKind::HorizontalBox | UiKind::WrapBox | UiKind::Grid | UiKind::Tabs)
        ) && self.size[0] <= 0.
            && self.width.is_none()
            && self
                .layout
                .as_ref()
                .is_none_or(|l| l.width == UiLength::Auto)
        {
            node.width = Val::Auto;
        }
        node.border = Edges::all(Val::Px(self.border.max(0.)));
        node
    }
}

fn base(widget: &Widget, parented: bool) -> Node {
    let mut node = Node {
        absolute: !parented,
        ..Node::default()
    };
    if widget.size[0] > 0. {
        node.width = Val::Px(widget.size[0]);
    } else if parented && widget.kind != UiKind::Image {
        node.width = Val::Percent(100.);
    }
    if widget.size[1] > 0. {
        node.height = Val::Px(widget.size[1]);
    }
    if !parented {
        let [fx, fy] = widget.anchor.fractions();
        node.left = Val::Percent(fx * 100.);
        node.top = Val::Percent(fy * 100.);
        node.margin = Edges {
            left: Val::Px(widget.offset[0]),
            top: Val::Px(widget.offset[1]),
            ..Edges::all(Val::Px(0.))
        };
    }
    match widget.kind {
        UiKind::Panel
        | UiKind::List
        | UiKind::VerticalBox
        | UiKind::HorizontalBox
        | UiKind::Grid
        | UiKind::Canvas
        | UiKind::WrapBox
        | UiKind::SizeBox
        | UiKind::ListView
        | UiKind::Tabs => {
            node.column = !matches!(
                widget.kind,
                UiKind::HorizontalBox | UiKind::WrapBox | UiKind::Tabs
            );
            node.row_gap = Val::Px(PANEL_GAP);
            node.padding = Edges::all(Val::Px(PANEL_PADDING));
            node.align_items = Align::Stretch;
            node.wrap = widget.kind == UiKind::WrapBox;
            if widget.kind == UiKind::Grid {
                node.display = Display::Grid;
                node.columns = 2;
            }
            if widget.kind.scrollable() {
                node.scroll_y = true;
                if widget.size[0] <= 0. {
                    node.width = Val::Px(280.);
                }
                if widget.size[1] <= 0. {
                    node.height = Val::Px(240.);
                }
            }
        }
        UiKind::Label | UiKind::RichText | UiKind::Tooltip => {
            node.padding = Edges::all(Val::Px(2.));
        }
        UiKind::Button | UiKind::Input | UiKind::Select => {
            node.padding = Edges::all(Val::Px(WIDGET_PADDING));
            node.justify_content = if widget.kind == UiKind::Button {
                Justify::Center
            } else {
                Justify::FlexStart
            };
            node.align_items = Align::Center;
        }
        UiKind::Slider | UiKind::Scrollbar | UiKind::Progress | UiKind::RadialProgress => {
            node.height = Val::Px(if widget.size[1] > 0. {
                widget.size[1]
            } else {
                KNOB
            });
            node.align_items = Align::Center;
            node.padding = Edges {
                left: Val::Px(0.),
                right: Val::Px(0.),
                top: Val::Px(4.),
                bottom: Val::Px(4.),
            };
        }
        UiKind::Toggle => {
            node.column_gap = Val::Px(PANEL_GAP);
            node.align_items = Align::Center;
            node.padding = Edges::all(Val::Px(WIDGET_PADDING));
        }
        UiKind::Image | UiKind::Spacer => {}
    }
    node
}
