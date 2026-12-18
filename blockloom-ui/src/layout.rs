//! Lays a screen's widgets out with Taffy, keeping the tree between frames
//! so a change to one label only measures that label again.

use crate::style::{Node, Val};
use crate::text::{Block, Fonts, Run, Segment};
use crate::widget::{Inner, KNOB, TRACK_HEIGHT, Widget};
use blockloom_core::ui::UiKind;
use std::collections::HashMap;
use taffy::{AvailableSpace, NodeId, TaffyTree};

/// How the screen fits the window: the safe-area insets already taken off,
/// and the reference size it scales against if it scales at all.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub insets: [f32; 4],
    pub reference_size: [f32; 2],
    pub scale_with_size: bool,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            insets: [0.; 4],
            reference_size: [1280., 720.],
            scale_with_size: false,
        }
    }
}

impl Frame {
    /// The canvas a screen lays out on in logical pixels, and the scale it
    /// is then drawn at: the window less its insets, divided by how much the
    /// screen scales with it.
    pub fn canvas(&self, viewport: Viewport) -> ([f32; 2], f32) {
        let sf = viewport.scale_factor;
        let size = [
            viewport.physical[0] as f32 / sf,
            viewport.physical[1] as f32 / sf,
        ];
        let [left, top, right, bottom] = self.insets;
        let available = [
            (size[0] - left - right).max(1.),
            (size[1] - top - bottom).max(1.),
        ];
        let reference = [
            self.reference_size[0].max(1.),
            self.reference_size[1].max(1.),
        ];
        let scale = if self.scale_with_size {
            (available[0] / reference[0])
                .min(available[1] / reference[1])
                .max(0.01)
        } else {
            1.
        };
        ([available[0] / scale, available[1] / scale], scale)
    }
}

/// The window in physical pixels, and how many of them make a logical one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub physical: [u32; 2],
    pub scale_factor: f32,
}

/// Where one widget ended up.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub id: String,
    /// Its box in physical pixels before any turn or scale.
    pub size: [f32; 2],
    /// Box centre to screen, in physical pixels, as `Affine2` columns.
    pub transform: [f32; 6],
    /// The axis-aligned box it covers on screen, in logical pixels.
    pub rect: [f32; 4],
    pub lines: Option<usize>,
    pub visible: bool,
}

/// Where one widget's box sits inside its parent before rounding, for a
/// painter that runs Taffy itself (the Bevy player): a node placed
/// absolutely at these numbers rounds to the core's box, since Taffy rounds
/// from the same unrounded positions.
#[derive(Debug, Clone, PartialEq)]
pub struct Local {
    pub id: String,
    /// From the parent's padding box (inside its border), physical pixels.
    pub location: [f32; 2],
    /// Its border box, physical pixels.
    pub size: [f32; 2],
}

/// A box inside a widget that it draws itself: its words, a bar's track or
/// a toggle's lamp. In physical pixels, placed like [`Placed`].
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub size: [f32; 2],
    pub transform: [f32; 6],
}

/// A placed widget with the parts a painter needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Parts {
    pub placed: Placed,
    pub widget: Widget,
    /// Its text box and the words in it.
    pub text: Option<(Part, Vec<Segment>)>,
    /// A bar's track or a toggle's lamp.
    pub inner: Option<Part>,
    /// Ids of the widgets it holds, in order.
    pub children: Vec<String>,
}

struct Entry {
    widget: Widget,
    node: NodeId,
    text: Option<NodeId>,
    parent_kind: Option<UiKind>,
}

/// A node's box after Taffy's rounding: where it sits in its parent, its
/// size, and the width left for its content.
struct Rounded {
    location: [f32; 2],
    size: [f32; 2],
    content_width: f32,
}

/// Taffy's `round` (`(v + 0.5).floor()`), without the libm call `floor`
/// becomes on baseline x86-64. Layouts stay far inside `i64`.
fn round(value: f32) -> f32 {
    let v = value + 0.5;
    let t = v as i64 as f32;
    if t > v { t - 1. } else { t }
}

/// A placed widget's size, transform and whether it and its parents show.
type Placing = ([f32; 2], [f32; 6], bool);

/// A laid-out screen.
pub struct Interface {
    tree: TaffyTree<Block>,
    fonts: Fonts,
    viewport_node: NodeId,
    root: NodeId,
    entries: Vec<Entry>,
    index: HashMap<String, usize>,
    viewport: Viewport,
    frame: Frame,
    scale: f32,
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

const IDENTITY: [f32; 6] = [1., 0., 0., 1., 0., 0.];

/// The axis-aligned box, in logical pixels, that a box of `size` physical
/// pixels covers once placed by `transform` about its centre.
pub fn aabb(size: [f32; 2], transform: [f32; 6], scale_factor: f32) -> [f32; 4] {
    let corners = [[-0.5, -0.5], [0.5, -0.5], [-0.5, 0.5], [0.5, 0.5]].map(|[u, v]| {
        let (x, y) = (u * size[0], v * size[1]);
        [
            transform[0] * x + transform[2] * y + transform[4],
            transform[1] * x + transform[3] * y + transform[5],
        ]
    });
    let fold = |axis: usize, f: fn(f32, f32) -> f32, start: f32| {
        corners.iter().map(|c| c[axis]).fold(start, f)
    };
    let (min_x, max_x) = (
        fold(0, f32::min, f32::INFINITY),
        fold(0, f32::max, f32::NEG_INFINITY),
    );
    let (min_y, max_y) = (
        fold(1, f32::min, f32::INFINITY),
        fold(1, f32::max, f32::NEG_INFINITY),
    );
    [
        min_x / scale_factor,
        min_y / scale_factor,
        (max_x - min_x) / scale_factor,
        (max_y - min_y) / scale_factor,
    ]
}

impl Interface {
    pub fn new(widgets: Vec<Widget>, frame: Frame, viewport: Viewport) -> Self {
        let mut tree = TaffyTree::new();
        // Rounded in `placed`, the way Taffy would, so a relayout doesn't
        // walk the whole tree.
        tree.disable_rounding();
        let viewport_node = tree
            .new_leaf(taffy::Style {
                display: taffy::Display::Grid,
                size: taffy::Size {
                    width: taffy::style_helpers::percent(1.),
                    height: taffy::style_helpers::percent(1.),
                },
                align_items: Some(taffy::AlignItems::START),
                justify_items: Some(taffy::AlignItems::START),
                ..Default::default()
            })
            .unwrap();
        let root = tree.new_leaf(taffy::Style::default()).unwrap();
        tree.add_child(viewport_node, root).unwrap();
        let mut interface = Self {
            tree,
            fonts: Fonts::default(),
            viewport_node,
            root,
            entries: Vec::new(),
            index: HashMap::new(),
            viewport,
            frame,
            scale: 1.,
        };
        interface.fit();
        interface.build(widgets);
        interface
    }

    fn sf(&self) -> f32 {
        self.viewport.scale_factor
    }

    /// Physical pixels per logical pixel.
    pub fn scale_factor(&self) -> f32 {
        self.sf()
    }

    /// The screen's own box: the window less its insets, scaled down when the
    /// screen scales with the window, then scaled back up about its centre.
    fn fit(&mut self) {
        let sf = self.sf();
        let [left, top, ..] = self.frame.insets;
        let (logical, scale) = self.frame.canvas(self.viewport);
        self.scale = scale;
        let node = Node {
            absolute: true,
            width: Val::Px(logical[0]),
            height: Val::Px(logical[1]),
            left: Val::Px(left + (self.scale - 1.) * logical[0] * 0.5),
            top: Val::Px(top + (self.scale - 1.) * logical[1] * 0.5),
            ..Node::default()
        };
        self.tree.set_style(self.root, node.to_taffy(sf)).unwrap();
    }

    fn runs(widget: &Widget) -> Vec<Run> {
        if widget.inner() == Inner::Rich {
            blockloom_core::ui::rich_text(&widget.text)
                .into_iter()
                .map(|run| Run {
                    text: run.text,
                    size: widget.text_size,
                    bold: run.bold,
                    italic: run.italic,
                })
                .collect()
        } else {
            vec![Run {
                text: widget.text.clone(),
                size: widget.text_size,
                bold: false,
                italic: false,
            }]
        }
    }

    fn build(&mut self, mut widgets: Vec<Widget>) {
        let ids: HashMap<String, usize> = widgets
            .iter()
            .enumerate()
            .map(|(i, w)| (w.id.clone(), i))
            .collect();
        let depth = |w: &Widget| {
            let mut depth = 0;
            let mut parent = w.parent.as_str();
            while let Some(&i) = ids.get(parent) {
                depth += 1;
                if depth > ids.len() {
                    break;
                }
                parent = widgets[i].parent.as_str();
            }
            depth
        };
        let depths: Vec<usize> = widgets.iter().map(depth).collect();
        let mut order: Vec<usize> = (0..widgets.len()).collect();
        order.sort_by_key(|&i| depths[i]);
        let mut taken: Vec<Option<Widget>> = widgets.drain(..).map(Some).collect();
        for i in order {
            let widget = taken[i].take().unwrap();
            let (under, parent_kind) = if widget.parent.is_empty() {
                (self.root, None)
            } else {
                match self.index.get(&widget.parent) {
                    Some(&p) => (self.entries[p].node, Some(self.entries[p].widget.kind)),
                    // A widget whose parent never draws never draws either.
                    None => continue,
                }
            };
            let sf = self.sf();
            let node = self
                .tree
                .new_leaf(widget.node(parent_kind).to_taffy(sf))
                .unwrap();
            let text = self.inner(&widget, node);
            self.tree.add_child(under, node).unwrap();
            self.index.insert(widget.id.clone(), self.entries.len());
            self.entries.push(Entry {
                widget,
                node,
                text,
                parent_kind,
            });
        }
    }

    fn text_node(&mut self, widget: &Widget) -> NodeId {
        let sf = self.sf();
        let block = Block::new(&mut self.fonts, &Self::runs(widget), sf);
        self.tree
            .new_leaf_with_context(Node::default().to_taffy(sf), block)
            .unwrap()
    }

    fn inner(&mut self, widget: &Widget, node: NodeId) -> Option<NodeId> {
        let sf = self.sf();
        match widget.inner() {
            Inner::None => None,
            Inner::Text | Inner::Rich => {
                let text = self.text_node(widget);
                self.tree.add_child(node, text).unwrap();
                Some(text)
            }
            Inner::Track => {
                let track = Node {
                    width: Val::Percent(100.),
                    height: Val::Px(TRACK_HEIGHT),
                    ..Node::default()
                };
                let track = self.tree.new_leaf(track.to_taffy(sf)).unwrap();
                self.tree.add_child(node, track).unwrap();
                None
            }
            Inner::Lamp => {
                let lamp = Node {
                    width: Val::Px(KNOB),
                    height: Val::Px(KNOB),
                    ..Node::default()
                };
                let lamp = self.tree.new_leaf(lamp.to_taffy(sf)).unwrap();
                let text = self.text_node(widget);
                self.tree.add_child(node, lamp).unwrap();
                self.tree.add_child(node, text).unwrap();
                Some(text)
            }
        }
    }

    /// Changes the words one widget shows. Only that widget is measured again.
    pub fn set_text(&mut self, id: &str, text: &str) -> bool {
        let Some(&i) = self.index.get(id) else {
            return false;
        };
        if self.entries[i].widget.text == text {
            return true;
        }
        self.entries[i].widget.text = text.to_string();
        if let Some(node) = self.entries[i].text {
            let block = Block::new(
                &mut self.fonts,
                &Self::runs(&self.entries[i].widget),
                self.viewport.scale_factor,
            );
            self.tree.set_node_context(node, Some(block)).unwrap();
        }
        true
    }

    /// Lays the whole screen out. Only what changed since the last call is
    /// computed again.
    pub fn compute(&mut self) {
        let available = taffy::Size {
            width: AvailableSpace::Definite(self.viewport.physical[0] as f32),
            height: AvailableSpace::Definite(self.viewport.physical[1] as f32),
        };
        self.tree
            .compute_layout_with_measure(
                self.viewport_node,
                available,
                |inputs, _, block, style| {
                    taffy::compute_leaf_layout(
                        inputs,
                        style,
                        |_, _| 0.,
                        |known, available| match block {
                            Some(block) => block.measure(known, available, style),
                            None => taffy::Size::ZERO,
                        },
                    )
                },
            )
            .unwrap();
    }

    /// Taffy's `round_layout`, for the fields placement reads.
    fn rounded(&self) -> HashMap<NodeId, Rounded> {
        let mut out = HashMap::with_capacity(self.entries.len() * 2 + 2);
        let mut stack = vec![(self.viewport_node, 0f32, 0f32)];
        while let Some((node, x, y)) = stack.pop() {
            let l = self.tree.layout(node).unwrap();
            let (x, y) = (x + l.location.x, y + l.location.y);
            let (w, h) = (l.size.width, l.size.height);
            let width = round(x + w) - round(x);
            let inset = round(x + l.padding.left) - round(x)
                + (round(x + w) - round(x + w - l.padding.right))
                + (round(x + l.border.left) - round(x))
                + (round(x + w) - round(x + w - l.border.right));
            out.insert(
                node,
                Rounded {
                    location: [round(l.location.x), round(l.location.y)],
                    size: [width, round(y + h) - round(y)],
                    content_width: width - inset,
                },
            );
            for child in self.tree.children(node).unwrap() {
                stack.push((child, x, y));
            }
        }
        out
    }

    fn local(
        &self,
        layout: &Rounded,
        parent_size: [f32; 2],
        shift: Option<[f32; 2]>,
        rotation: f32,
        scale: f32,
    ) -> ([f32; 2], [f32; 6]) {
        let size = layout.size;
        let center = [
            layout.location[0] + 0.5 * (size[0] - parent_size[0]),
            layout.location[1] + 0.5 * (size[1] - parent_size[1]),
        ];
        let [s, c] = [rotation.to_radians().sin(), rotation.to_radians().cos()];
        let t = shift.map_or([0., 0.], |[fx, fy]| [fx * size[0], fy * size[1]]);
        (
            size,
            [
                c * scale,
                s * scale,
                -s * scale,
                c * scale,
                t[0] + center[0],
                t[1] + center[1],
            ],
        )
    }

    /// Every widget's unrounded box in its parent, in the order given.
    /// Call after [`Self::compute`].
    pub fn locals(&self) -> Vec<Local> {
        self.entries
            .iter()
            .map(|entry| {
                let l = self.tree.layout(entry.node).unwrap();
                let border = self
                    .tree
                    .parent(entry.node)
                    .map_or(taffy::Rect::ZERO, |p| self.tree.layout(p).unwrap().border);
                Local {
                    id: entry.widget.id.clone(),
                    location: [l.location.x - border.left, l.location.y - border.top],
                    size: [l.size.width, l.size.height],
                }
            })
            .collect()
    }

    /// Every widget's box, in the order given.
    pub fn placed(&mut self) -> Vec<Placed> {
        let sf = self.sf();
        let rounded = self.rounded();
        let (root_size, root_local) =
            self.local(&rounded[&self.root], [0., 0.], None, 0., self.scale);
        let root = mul(IDENTITY, root_local);
        let mut at: Vec<Option<Placing>> = vec![None; self.entries.len()];
        // Entries are stored parents first.
        for i in 0..self.entries.len() {
            let entry = &self.entries[i];
            let (parent_size, parent, parent_shown) = match self.index.get(&entry.widget.parent) {
                Some(&p) => at[p].unwrap(),
                None => (root_size, root, true),
            };
            // A scrolling list moves what it holds up by its scroll, in
            // whole physical pixels as Bevy's scroll position does.
            let scrolled = self
                .index
                .get(&entry.widget.parent)
                .map_or(0., |&p| round(self.entries[p].widget.scroll * sf));
            let in_canvas = entry.parent_kind == Some(UiKind::Canvas);
            let (size, local) = self.local(
                &rounded[&entry.node],
                parent_size,
                entry.widget.self_shift(in_canvas),
                if entry.widget.anchored(in_canvas) {
                    entry.widget.rotation
                } else {
                    0.
                },
                1.,
            );
            let mut local = local;
            local[5] -= scrolled;
            at[i] = Some((size, mul(parent, local), parent_shown && entry.widget.shown));
        }
        let mut placed = Vec::with_capacity(self.entries.len());
        for i in 0..self.entries.len() {
            let (size, transform, shown) = at[i].unwrap();
            let entry = &self.entries[i];
            let lines = entry.text.and_then(|text| {
                let width = rounded[&text].content_width;
                self.tree
                    .get_node_context_mut(text)
                    .map(|block| block.lines_at(width))
            });
            let entry = &self.entries[i];
            placed.push(Placed {
                id: entry.widget.id.clone(),
                size,
                transform,
                rect: aabb(size, transform, sf),
                lines,
                visible: shown && size[0] > 0. && size[1] > 0.,
            });
        }
        placed
    }

    /// Every widget's box with its parts, in the order given.
    pub fn parts(&mut self) -> Vec<Parts> {
        let placed = self.placed();
        let rounded = self.rounded();
        let mut children: Vec<Vec<String>> = vec![Vec::new(); self.entries.len()];
        for entry in &self.entries {
            if let Some(&p) = self.index.get(&entry.widget.parent) {
                children[p].push(entry.widget.id.clone());
            }
        }
        let mut out = Vec::with_capacity(placed.len());
        for ((i, placed), children) in placed.into_iter().enumerate().zip(children) {
            let node = self.entries[i].node;
            let part = |child: NodeId| {
                let (size, local) = self.local(&rounded[&child], placed.size, None, 0., 1.);
                Part {
                    size,
                    transform: mul(placed.transform, local),
                }
            };
            let kids = self.tree.children(node).unwrap();
            let text_node = self.entries[i].text;
            let inner = kids
                .iter()
                .copied()
                .find(|k| Some(*k) != text_node)
                .map(part);
            let text_part = text_node.map(part);
            let text = text_node.zip(text_part).map(|(t, p)| {
                let width = rounded[&t].content_width;
                let segments = self
                    .tree
                    .get_node_context_mut(t)
                    .map(|block| block.segments(width))
                    .unwrap_or_default();
                (p, segments)
            });
            out.push(Parts {
                placed,
                widget: self.entries[i].widget.clone(),
                text,
                inner,
                children,
            });
        }
        out
    }

    /// The widgets in the order they were laid out, parents first.
    pub fn widgets(&self) -> impl Iterator<Item = &Widget> {
        self.entries.iter().map(|e| &e.widget)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}
