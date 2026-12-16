//! A reference-size layout for placing scene widgets without starting a game.
mod resize;
mod rotation;
use super::{Designer, UiDocument, UiEdit, UiKind, UiWidget};
use blockloom_core::ui::{UiLength, UiScale, UiTheme};
use gpui::{prelude::*, *};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) struct Row {
    pub index: usize,
    pub depth: usize,
    pub branch: bool,
}

#[derive(Default)]
pub(super) struct Tree {
    pub rows: Vec<Row>,
    pub indices: HashMap<String, usize>,
    canvases: HashSet<String>,
}

impl Tree {
    pub fn new(doc: &UiDocument) -> Self {
        let mut tree = Self::default();
        let mut children = HashMap::<&str, Vec<usize>>::new();
        for (i, w) in doc.widgets.iter().enumerate() {
            let e = &w.element;
            tree.indices.insert(e.id.clone(), i);
            if e.kind == UiKind::Canvas {
                tree.canvases.insert(e.id.clone());
            }
            children.entry(&e.parent).or_default().push(i);
        }
        let mut stack = vec![("", 0)];
        while let Some((id, depth)) = stack.pop() {
            if depth > 0 {
                tree.rows.push(Row {
                    index: tree.indices[id],
                    depth: depth - 1,
                    branch: children.contains_key(id),
                });
            }
            if let Some(kids) = children.remove(id) {
                stack.extend(
                    kids.iter()
                        .rev()
                        .map(|&i| (doc.widgets[i].element.id.as_str(), depth + 1)),
                );
            }
        }
        tree
    }

    pub fn free(&self, w: &UiWidget) -> bool {
        w.world_actor.is_empty()
            && (w.element.parent.is_empty()
                || self.canvases.contains(&w.element.parent)
                || w.layout.as_ref().is_some_and(|l| l.absolute))
    }
}

#[derive(Default)]
pub(super) struct Viewport {
    zoom: Option<f32>,
    pan: Point<Pixels>,
    panning: Option<Point<Pixels>>,
}
impl Viewport {
    pub fn changed(&self) -> bool {
        self.zoom.is_some() || self.pan != Point::default()
    }

    fn scroll(
        &mut self,
        ev: &ScrollEvent,
        compositor: &str,
        center: Point<Pixels>,
        fit: f32,
        drag: Option<&mut Drag>,
    ) {
        let delta = blockstitch_gpui::scroll::scroll_pixels(
            ev,
            blockstitch_gpui::scroll::LINE_HEIGHT,
            compositor,
        );
        if ev.modifiers.control || ev.modifiers.platform {
            let old = self.zoom.unwrap_or(fit);
            let step = if ev.delta.precise() {
                20.
            } else {
                blockstitch_gpui::scroll::LINE_HEIGHT * 3.
            };
            let next = (old * 1.12f32.powf(f32::from(delta.y) / step)).clamp(0.1, 8.);
            let ratio = next / old;
            self.zoom = Some(next);
            self.pan = self.pan + (ev.position - center) * (1. - ratio);
            if let Some(drag) = drag {
                drag.start = ev.position + (drag.start - ev.position) * ratio;
                drag.scale *= ratio;
                drag.position = ev.position;
            }
        } else {
            let pan = if ev.modifiers.shift && delta.y != px(0.) {
                point(delta.y, px(0.))
            } else {
                delta
            };
            self.pan = self.pan + pan;
            if let Some(drag) = drag {
                drag.start = drag.start + pan;
                drag.position = ev.position;
            }
        }
    }
}

pub(super) struct Drag {
    start: Point<Pixels>,
    position: Point<Pixels>,
    parent: TransformationMatrix,
    scale: f32,
    resize: Option<resize::Grip>,
    targets: BTreeSet<usize>,
}

impl Drag {
    fn edit(&self, doc: &UiDocument) -> Option<UiEdit> {
        let edits = self
            .targets
            .iter()
            .filter_map(|&i| self.change(&doc.widgets[i]))
            .collect();
        super::hierarchy::batch(edits)
    }

    fn change(&self, w: &UiWidget) -> Option<UiEdit> {
        let delta = rotation::local_delta(self.parent, self.position - self.start);
        let d = [f32::from(delta.x), f32::from(delta.y)];
        if d[0].abs().max(d[1].abs()) < 2. {
            return None;
        }
        if let Some(grip) = self.resize {
            return grip.change(w, self.position - self.start, self.scale);
        }
        let offset = std::array::from_fn(|i| w.element.offset[i] + (d[i] / self.scale).round());
        Some(UiEdit::Move {
            id: w.element.id.clone(),
            offset,
        })
    }
}

// Fixed and proportional parts of the box before applying its anchor.
pub(super) fn placement(
    w: &UiWidget,
    size: [f32; 2],
    resizing: bool,
) -> ([f32; 2], [f32; 2], [f32; 2]) {
    let lengths = if resizing { None } else { w.layout.as_ref() }
        .map(|l| [l.width, l.height])
        .unwrap_or_default();
    let mut fixed = [0.; 2];
    let mut percent = [0.; 2];
    for axis in 0..2 {
        match lengths[axis] {
            UiLength::Percent(n) => percent[axis] = n / 100.,
            UiLength::Px(n) => fixed[axis] = n,
            UiLength::Auto => {
                fixed[axis] = if size[axis] > 0. {
                    size[axis]
                } else {
                    [100., 32.][axis]
                }
            }
        }
    }
    (fixed, percent, resize::anchor(w))
}

fn authored_color(text: &str) -> Option<Hsla> {
    let digits = text.strip_prefix('#')?;
    let n = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some(rgb(n).into()),
        8 => Some(rgba(n).into()),
        _ => None,
    }
}

impl Designer {
    fn begin_drag(
        &mut self,
        index: usize,
        resize: Option<resize::Grip>,
        scale: f32,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let w = &self.document.widgets[index];
        let id = w.element.id.clone();
        let parent = w.element.parent.clone();
        let free = self.tree.free(w);
        if self.hierarchy.flags.locked.contains(&id) {
            return;
        }
        if self.hierarchy.multiple
            || event.modifiers.shift
            || event.modifiers.control
            || event.modifiers.platform
        {
            self.focus.focus(window, cx);
            self.drag = None;
            self.toggle_selection(&id);
            self.reveal();
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if !self.picked(&id) || resize.is_some() {
            self.select(id, window, cx);
        } else {
            self.focus.focus(window, cx);
        }
        let targets = std::iter::once(&self.selected)
            .chain(&self.hierarchy.extra)
            .filter_map(|id| self.tree.indices.get(id).copied())
            .collect::<BTreeSet<_>>();
        if free
            && targets.iter().all(|&i| {
                let w = &self.document.widgets[i];
                w.element.parent == parent
                    && self.tree.free(w)
                    && !self.hierarchy.flags.locked.contains(&w.element.id)
                    && !self.hierarchy.flags.hidden.contains(&w.element.id)
            })
        {
            self.drag = Some(Drag {
                targets,
                start: event.position,
                position: event.position,
                parent: Default::default(),
                scale,
                resize,
            });
        }
        cx.stop_propagation();
    }

    fn finish_drag(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut drag) = self.drag.take() {
            drag.position = event.position;
            if let Some(edit) = drag.edit(&self.document) {
                self.submit(edit, cx);
            }
            cx.notify();
        }
    }

    fn stage_widget(
        &self,
        i: usize,
        w: &UiWidget,
        scale: f32,
        rotation: Option<rotation::Pose>,
        hits: Option<rotation::Hits>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let e = &w.element;
        let selected = self.picked(&e.id);
        let locked = self.hierarchy.flags.locked.contains(&e.id);
        let free = self.tree.free(w);
        let mut offset = e.offset;
        let mut size = e.size;
        let draft = self
            .drag
            .as_ref()
            .filter(|d| d.targets.contains(&i))
            .and_then(|d| d.change(w));
        let resizing = matches!(draft, Some(UiEdit::Resize { .. }));
        match draft {
            Some(UiEdit::Move { offset: o, .. }) => offset = o,
            Some(UiEdit::Resize {
                offset: o, size: s, ..
            }) => {
                offset = o;
                size = s;
            }
            _ => {}
        }
        let layout = w.layout.as_ref();
        let (fixed, percent, anchor) = placement(w, size, resizing);
        let dimensions = fixed.map(|n| px(n * scale));
        let position: [_; 2] = std::array::from_fn(|axis| {
            px((offset[axis] + w.fx.offset[axis]) * scale) - dimensions[axis] * anchor[axis]
        });
        let paint = self
            .document
            .styles
            .get(&w.class)
            .map(|s| w.style.normal.over(&s.normal));
        let style = paint.as_ref().unwrap_or(&w.style.normal);
        let light = self.document.theme == UiTheme::Light;
        let text = style
            .text_color
            .as_deref()
            .and_then(authored_color)
            .unwrap_or_else(|| if light { black() } else { white() });
        let muted = if light { rgb(0xe1e5eb) } else { rgb(0x34383f) };
        let bg = style
            .background
            .as_deref()
            .and_then(authored_color)
            .unwrap_or_else(|| match e.kind {
                UiKind::Label | UiKind::RichText | UiKind::Canvas | UiKind::Spacer => {
                    transparent_black()
                }
                UiKind::Button => self.kit.c("accent"),
                _ => muted.into(),
            });
        let accent = self.kit.c("accent");
        let border = style
            .border_color
            .as_deref()
            .and_then(authored_color)
            .unwrap_or(self.kit.c("border"));
        let mut item = div()
            .id(("ui-widget", i))
            .relative()
            .flex()
            .flex_none()
            .bg(bg)
            .opacity(w.fx.opacity)
            .text_color(text)
            .text_size(px((style.text_size.unwrap_or(16.) * scale).clamp(8., 128.)))
            .rounded(px((style.radius.unwrap_or(5.) * scale).clamp(0., 200.)))
            .border(px(if selected {
                2.
            } else {
                (style.border_width.unwrap_or(1.) * scale).clamp(1., 32.)
            }))
            .border_color(if selected { accent } else { border })
            .when(!locked && rotation.is_none(), |item| {
                item.hover(move |s| s.border_color(accent))
                    .cursor(if free {
                        CursorStyle::OpenHand
                    } else {
                        CursorStyle::PointingHand
                    })
                    .when(hits.is_none(), |item| {
                        item.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event, window, cx| {
                                this.begin_drag(i, None, scale, event, window, cx)
                            }),
                        )
                    })
            });
        item = if percent[0] > 0. {
            item.w(relative(percent[0]))
        } else {
            item.w(dimensions[0])
        };
        item = if percent[1] > 0. {
            item.h(relative(percent[1]))
        } else {
            item.h(dimensions[1])
        };
        if free {
            item = item
                .absolute()
                .left(relative(anchor[0] * (1. - percent[0])))
                .top(relative(anchor[1] * (1. - percent[1])))
                .ml(position[0])
                .mt(position[1]);
        }
        if super::can_parent(w) {
            let gap = layout.map_or(8., |l| l.gap);
            let [l, t, r, b] = layout.map_or([0.; 4], |l| l.padding);
            item = item
                .gap(px(gap * scale))
                .pl(px(l * scale))
                .pt(px(t * scale))
                .pr(px(r * scale))
                .pb(px(b * scale));
            item = match e.kind {
                UiKind::HorizontalBox => item.flex_row(),
                UiKind::Grid | UiKind::WrapBox => item.flex_row().flex_wrap(),
                _ => item.flex_col(),
            };
        } else {
            item = item.items_center().justify_center();
        }
        let label = if e.content.is_empty() && !super::can_parent(w) {
            format!("{:?}", e.kind)
        } else {
            e.content.clone()
        };
        if let (Some(pose), Some(hits)) = (rotation, hits.as_ref()) {
            let paint = rotation::Paint {
                index: i,
                interactive: !locked,
                rotation: w.fx.rotation,
                background: bg,
                stroke: if selected { accent } else { border },
                width: if selected {
                    2.
                } else {
                    (style.border_width.unwrap_or(1.) * scale).clamp(1., 32.)
                },
                radius: (style.radius.unwrap_or(5.) * scale).clamp(0., 200.),
                label,
                font_size: (style.text_size.unwrap_or(16.) * scale).clamp(8., 128.),
                color: text,
            };
            item = item
                .bg(transparent_black())
                .border_color(transparent_black())
                .child(pose.layer(paint, hits.clone()));
        } else {
            if let Some(hits) = hits
                && !locked
            {
                item = item.child(hits.ordinary(i));
            }
            if !label.is_empty() {
                item = item.child(div().truncate().child(label));
            }
        }
        item
    }

    pub fn stage(&self, group: Option<super::arrange::Group>, cx: &Context<Self>) -> Stateful<Div> {
        let [w, h] = self.document.reference_size.map(|n| n.max(1.));
        let area = self.area;
        let fit = (f32::from(area.width) / w)
            .min(f32::from(area.height) / h)
            .max(0.001);
        let fit = self.viewport.zoom.unwrap_or(fit);
        let [left, top, right, bottom] = self.document.safe_area;
        let inner_w = (w - left - right).max(1.);
        let inner_h = (h - top - bottom).max(1.);
        let scale = if self.document.scale == UiScale::ScaleWithSize {
            fit * (inner_w / w).min(inner_h / h).max(0.01)
        } else {
            fit
        };
        let frame = self.frame.clone();
        let mut scene = div()
            .relative()
            .left(self.viewport.pan.x)
            .top(self.viewport.pan.y)
            .flex_none()
            .w(px(w * fit))
            .h(px(h * fit))
            .overflow_hidden()
            .bg(match self.document.theme {
                UiTheme::Light => rgb(0xf5f6f8),
                UiTheme::Dark => rgb(0x18191d),
                UiTheme::HighContrast => rgb(0),
            });
        let safe = div()
            .absolute()
            .left(px(left * fit))
            .top(px(top * fit))
            .w(px(inner_w * fit))
            .h(px(inner_h * fit))
            .child(
                canvas(|_, _, _| (), move |bounds, _, _, _| frame.set(bounds))
                    .size_full()
                    .absolute()
                    .top_0()
                    .left_0(),
            );
        if let Some(group) = group.as_ref().filter(|g| g.parent.is_none()) {
            group
                .extent
                .set(Some([inner_w * fit / scale, inner_h * fit / scale]));
        }
        let mut containers = HashMap::<&str, Vec<Stateful<Div>>>::new();
        #[cfg(not(target_arch = "wasm32"))]
        let samples = self.timeline_samples();
        let hits = rotation::Hits::default();
        let mut poses = HashMap::<&str, rotation::Pose>::new();
        for row in &self.tree.rows {
            let w = &self.document.widgets[row.index];
            #[cfg(not(target_arch = "wasm32"))]
            let w = samples.get(&row.index).unwrap_or(w);
            if let Some(parent) = poses.get(w.element.parent.as_str()) {
                poses.insert(&w.element.id, parent.child());
            } else if w.fx.rotation.rem_euclid(360.) != 0. {
                poses.insert(&w.element.id, rotation::Pose::default());
            }
        }
        let mixed = !poses.is_empty();
        let overlay = resize::Overlay::default();
        for row in self.tree.rows.iter().rev() {
            let w = &self.document.widgets[row.index];
            if self.hierarchy.flags.hidden.contains(&w.element.id) {
                containers.remove(w.element.id.as_str());
                continue;
            }
            #[cfg(not(target_arch = "wasm32"))]
            let w = samples.get(&row.index).unwrap_or(w);
            let pose = poses.remove(w.element.id.as_str());

            let mut item = self.stage_widget(
                row.index,
                w,
                scale,
                pose.clone(),
                mixed.then(|| hits.clone()),
                cx,
            );
            if let Some(group) = group.as_ref().filter(|g| g.parent == Some(row.index)) {
                let extent = group.extent.clone();
                item = item.child(
                    canvas(
                        move |bounds, _, _| {
                            extent.set(Some(
                                [bounds.size.width, bounds.size.height]
                                    .map(|n| f32::from(n) / scale),
                            ));
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
                );
            }
            if let Some(children) = containers.remove(w.element.id.as_str()) {
                item = item.children(children.into_iter().rev());
            }
            if self.selected == w.element.id
                && self.tree.free(w)
                && self.hierarchy.extra.is_empty()
                && !self.hierarchy.multiple
                && !self.hierarchy.flags.locked.contains(&w.element.id)
            {
                let draft = self.drag.as_ref().and_then(|drag| match drag.change(w) {
                    Some(UiEdit::Resize { size, .. }) => Some(size),
                    _ => None,
                });
                item = item.child(overlay.clone().measure(row.index, w, pose, scale, draft));
            }
            containers.entry(&w.element.parent).or_default().push(item);
        }
        if let Some(roots) = containers.remove("") {
            scene = scene.child(safe.children(roots.into_iter().rev()));
        } else {
            scene = scene
                .child(safe)
                .flex()
                .items_center()
                .justify_center()
                .text_color(self.kit.c("textDim"))
                .child(if self.document.widgets.is_empty() {
                    "Choose a widget to add it to the scene."
                } else {
                    "All widgets are hidden. Use the hierarchy to show them."
                });
        }
        let view = cx.entity().downgrade();
        scene = scene.child(overlay.layer(scale, self.kit.c("accent"), view.clone()));
        div()
            .id("ui-stage")
            .flex()
            .relative()
            .items_center()
            .justify_center()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let center = this.frame.get().origin
                    + point(px((w / 2. - left) * fit), px((h / 2. - top) * fit));
                this.viewport
                    .scroll(ev, cx.compositor_name(), center, fit, this.drag.as_mut());
                cx.stop_propagation();
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.viewport.panning = Some(ev.position);
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _, _, _| this.viewport.panning = None),
            )
            .on_mouse_up_out(
                MouseButton::Middle,
                cx.listener(|this, _, _, _| this.viewport.panning = None),
            )
            .on_drop(
                cx.listener(move |this, drag: &super::PaletteDrag, window, cx| {
                    let at = window.mouse_position();
                    let frame = this.frame.get();
                    if !frame.contains(&at) {
                        return;
                    }
                    let p = at - frame.origin;
                    let mut edit = super::create(&this.document, None, drag.0);
                    if let UiEdit::Create { widget } = &mut edit {
                        widget.element.offset =
                            [f32::from(p.x), f32::from(p.y)].map(|v| (v / scale).round());
                    }
                    this.focus.focus(window, cx);
                    this.submit(edit, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if let Some(hit) = hits.at(event.position) {
                        this.begin_drag(hit.index, None, scale, event, window, cx);
                        if let Some(drag) = &mut this.drag {
                            drag.parent = hit.parent;
                        }
                    } else {
                        this.select(String::new(), window, cx)
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if let Some(previous) = this.viewport.panning.take()
                    && event.pressed_button == Some(MouseButton::Middle)
                {
                    this.viewport.pan = this.viewport.pan + (event.position - previous);
                    this.viewport.panning = Some(event.position);
                    cx.notify();
                    return;
                }
                if let Some(drag) = &mut this.drag {
                    if event.dragging() {
                        drag.position = event.position;
                    } else {
                        this.drag = None;
                    }
                    cx.notify();
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_drag))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        if bounds.size != area {
                            window.on_next_frame(move |_, cx| {
                                let _ = view.update(cx, |this, cx| {
                                    this.area = bounds.size;
                                    cx.notify();
                                });
                            });
                        }
                    },
                )
                .size_full()
                .absolute(),
            )
            .child(scene)
    }
}

#[cfg(test)]
mod tests {
    use super::{Drag, UiDocument, UiEdit, UiKind, UiWidget, point, px};
    use crate::interface::create;
    use blockloom_core::ui::UiAnchor;
    #[test]
    fn a_group_drag_moves_only_selected_widgets_in_one_scaled_edit() {
        let mut doc = UiDocument::default();
        for kind in [UiKind::Label, UiKind::Button, UiKind::Image] {
            doc.apply_edit(&create(&doc, None, kind)).unwrap();
        }
        let mut drag = Drag {
            start: point(px(30.), px(60.)),
            position: point(px(31.), px(60.)),
            parent: Default::default(),
            scale: 0.5,
            resize: None,
            targets: [0, 2].into(),
        };
        assert_eq!(drag.edit(&doc), None);
        drag.position = point(px(50.), px(55.));
        let edit = drag.edit(&doc).unwrap();
        assert!(matches!(&edit, UiEdit::Batch { edits } if edits.len() == 2));
        let moved = doc.with_edit(&edit).unwrap();
        assert_eq!(moved.widgets[0].element.offset, [60., 10.]);
        assert_eq!(moved.widgets[1], doc.widgets[1]);
        assert_eq!(moved.widgets[2].element.offset, [84., 106.]);
    }

    #[test]
    fn drag_projects_the_pointer_into_the_parent_plane_before_unscaling() {
        let mut widget = UiWidget::default();
        widget.element.offset = [4., 8.];
        widget.fx.rotation = -35.;
        let drag = Drag {
            start: point(px(10.), px(50.)),
            position: point(px(5.), px(70.)),
            parent: gpui::TransformationMatrix::unit()
                .rotate(gpui::Radians(std::f32::consts::FRAC_PI_2)),
            scale: 0.5,
            resize: None,
            targets: Default::default(),
        };
        assert_eq!(
            drag.change(&widget),
            Some(UiEdit::Move {
                id: widget.element.id,
                offset: [44., 18.]
            })
        );
    }

    #[test]
    fn interface_uses_the_same_wheel_and_touchpad_units_as_code() {
        let mut viewport = super::Viewport::default();
        let center = point(px(120.), px(60.));
        let mut event = gpui::ScrollEvent {
            position: center,
            delta: gpui::ScrollDelta::Lines(point(0., -3.)),
            source: gpui::ScrollSource::Pointer,
            ..Default::default()
        };
        viewport.scroll(&event, "Wayland", center, 1., None);
        assert_eq!(viewport.pan, point(px(0.), px(-72.)));
        event.delta = gpui::ScrollDelta::Pixels(point(px(1.5), px(3.75)));
        viewport.scroll(&event, "Wayland", center, 1., None);
        assert_eq!(viewport.pan, point(px(1.), px(-69.5)));
        event.modifiers.control = true;
        event.delta = gpui::ScrollDelta::Lines(point(0., 3.));
        viewport.scroll(&event, "X11", center, 1., None);
        assert_eq!(viewport.zoom, Some(1.12));

        viewport.zoom = None;
        event.modifiers.control = false;
        event.modifiers.platform = true;
        event.delta = gpui::ScrollDelta::Pixels(point(px(0.), px(60.)));
        viewport.scroll(&event, "Wayland", center, 1., None);
        assert_eq!(viewport.zoom, Some(1.12));
        assert_eq!(viewport.pan, point(px(1.), px(-69.5)));
    }

    #[test]
    fn zoom_at_pointer_preserves_active_resize_and_scrolling_adjusts_its_origin() {
        let mut widget = UiWidget::default();
        widget.element.size = [60., 120.];
        let mut drag = Drag {
            start: point(px(440.), px(120.)),
            position: point(px(453.), px(128.)),
            scale: 0.5,
            targets: Default::default(),
            parent: Default::default(),
            resize: Some(super::resize::Grip {
                direction: [1., 1.],
                size: widget.element.size,
                pose: Default::default(),
                rotation: 0.,
            }),
        };
        let before = drag.change(&widget);
        let mut viewport = super::Viewport::default();
        let center = point(px(348.), px(164.));
        let mut scroll = gpui::ScrollEvent {
            position: drag.position,
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(55.))),
            ..Default::default()
        };
        scroll.modifiers.control = true;
        viewport.scroll(&scroll, "", center, 0.5, Some(&mut drag));
        assert_eq!(before, drag.change(&widget));
        let error = (scroll.position - center) * (drag.scale / 0.5) + viewport.pan + center
            - scroll.position;
        assert!(f32::from(error.x).abs() < 0.001 && f32::from(error.y).abs() < 0.001);
        scroll.modifiers.control = false;
        scroll.modifiers.shift = true;
        let start = drag.start;
        viewport.scroll(&scroll, "", center, 0.5, Some(&mut drag));
        assert_eq!(drag.start, start + point(px(55.), px(0.)));
    }

    #[test]
    fn resizing_a_centred_widget_keeps_the_opposite_corner_still_at_half_scale() {
        let mut w = UiWidget::default();
        w.element.anchor = UiAnchor::Center;
        w.element.id = "banner".into();
        w.element.size = [120., 60.];
        let mut drag = Drag {
            start: point(px(30.), px(60.)),
            position: point(px(50.), px(65.)),
            parent: Default::default(),
            scale: 0.5,
            resize: Some(super::resize::Grip {
                direction: [1., 1.],
                size: w.element.size,
                pose: Default::default(),
                rotation: 0.,
            }),
            targets: Default::default(),
        };
        assert_eq!(
            drag.change(&w),
            Some(UiEdit::Resize {
                id: "banner".into(),
                size: [160., 70.],
                offset: [20., 5.]
            })
        );
        drag.resize = None;
        assert_eq!(
            drag.change(&w),
            Some(UiEdit::Move {
                id: "banner".into(),
                offset: [40., 10.]
            })
        );
        drag.position = drag.start;
        assert_eq!(drag.change(&w), None);
    }
}
