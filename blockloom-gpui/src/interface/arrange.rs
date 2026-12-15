//! Align free siblings in the shared parent frame, before its rotation.
use super::{Designer, Tree, UiDocument, UiEdit, hierarchy, stage, title};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

pub(super) type Selection = Result<Group, &'static str>;

#[derive(Clone)]
pub(super) struct Group {
    pub parent: Option<usize>,
    pub extent: Rc<Cell<Option<[f32; 2]>>>,
    members: Rc<[usize]>,
}

#[derive(Clone, Copy)]
enum Arrange {
    Start,
    Center,
    End,
    Space,
}

fn group(
    doc: &UiDocument,
    tree: &Tree,
    flags: &hierarchy::Flags,
    members: Rc<[usize]>,
) -> Selection {
    if members.len() < 2 {
        return Err("Select at least two siblings to align them.");
    }
    let parent = &doc.widgets[members[0]].element.parent;
    for &i in members.iter() {
        let w = &doc.widgets[i];
        if &w.element.parent != parent || !tree.free(w) {
            return Err("Select free widgets with the same parent to align them.");
        }
        if flags.locked.contains(&w.element.id) || flags.hidden.contains(&w.element.id) {
            return Err("Show and unlock all selected widgets to align them.");
        }
        if w.fx.rotation.rem_euclid(360.) != 0. {
            return Err("Reset widget rotation before aligning.");
        }
    }
    Ok(Group {
        parent: tree.indices.get(parent).copied(),
        extent: Default::default(),
        members,
    })
}

impl Group {
    fn edit(
        &self,
        doc: &UiDocument,
        axis: usize,
        op: Arrange,
    ) -> Result<Option<UiEdit>, &'static str> {
        let extent = self
            .extent
            .get()
            .ok_or("Show the parent before aligning its children.")?[axis];
        let mut spans = Vec::with_capacity(self.members.len());
        for &i in self.members.iter() {
            let w = &doc.widgets[i];
            let (fixed, percent, anchor) = stage::placement(w, w.element.size, false);
            let size = fixed[axis] + percent[axis] * extent;
            let start = (extent - size) * anchor[axis] + w.element.offset[axis] + w.fx.offset[axis];
            spans.push((&w.element, start, size));
        }
        let mut moves = Vec::new();
        let mut shift = |e: &super::UiElement, delta: f32| {
            if delta.abs() > 0.005 {
                let mut offset = e.offset;
                offset[axis] = ((offset[axis] + delta) * 100.).round() / 100.;
                moves.push(UiEdit::Move {
                    id: e.id.clone(),
                    offset,
                });
            }
        };
        if matches!(op, Arrange::Space) {
            if spans.len() < 3 {
                return Err("Select at least three siblings to space them evenly.");
            }
            spans.sort_by(|(_, a, w), (_, b, h)| (a + w * 0.5).total_cmp(&(b + h * 0.5)));
            let first = spans[0];
            let last = spans[spans.len() - 1];
            let total: f32 = spans.iter().map(|s| s.2).sum();
            let gap = (last.1 + last.2 - first.1 - total) / (spans.len() - 1) as f32;
            let mut next = first.1 + first.2 + gap;
            for &(e, start, size) in &spans[1..spans.len() - 1] {
                shift(e, next - start);
                next += size + gap;
            }
        } else {
            let lo = spans.iter().map(|s| s.1).fold(f32::INFINITY, f32::min);
            let hi = spans
                .iter()
                .map(|s| s.1 + s.2)
                .fold(f32::NEG_INFINITY, f32::max);
            for (e, start, size) in spans {
                let target = match op {
                    Arrange::Start => lo,
                    Arrange::Center => (lo + hi - size) * 0.5,
                    Arrange::End => hi - size,
                    Arrange::Space => unreachable!(),
                };
                shift(e, target - start);
            }
        }
        Ok(hierarchy::batch(moves))
    }
}

impl Designer {
    pub(super) fn arrangement(&self) -> Selection {
        if self.hierarchy.extra.is_empty() {
            return Err("Select at least two siblings to align them.");
        }
        let roots = hierarchy::selection_roots(
            &self.document,
            &self.tree,
            &self.selected,
            &self.hierarchy.extra,
        );
        group(
            &self.document,
            &self.tree,
            &self.hierarchy.flags,
            roots.collect(),
        )
    }

    pub(super) fn arrange_controls(&self, selection: &Selection, cx: &Context<Self>) -> Div {
        use Arrange::*;
        let mut panel = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .mt_2()
            .child(title("Align"));
        let group = match selection {
            Ok(group) => group,
            Err(reason) => {
                return panel.child(div().text_color(self.kit.c("textDim")).child(*reason));
            }
        };
        let button = |name, axis, op| {
            let group = group.clone();
            self.action(name)
                .flex_1()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.problem = None;
                    match group.edit(&this.document, axis, op) {
                        Ok(Some(edit)) => this.submit(edit, cx),
                        Ok(None) => {}
                        Err(reason) => this.problem = Some(reason.into()),
                    }
                    cx.notify();
                }))
        };
        for (axis, labels) in [["Left", "Center", "Right"], ["Top", "Middle", "Bottom"]]
            .into_iter()
            .enumerate()
        {
            let mut row = div().flex().gap_1();
            for (name, op) in labels.into_iter().zip([Start, Center, End]) {
                row = row.child(button(name, axis, op));
            }
            panel = panel.child(row);
        }
        if group.members.len() >= 3 {
            panel = panel.child(title("Space evenly").mt_2()).child(
                div()
                    .flex()
                    .gap_1()
                    .child(button("Across", 0, Space))
                    .child(button("Down", 1, Space)),
            );
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{Arrange, Rc, Tree, UiDocument, UiEdit, group, hierarchy};
    use crate::interface::{UiAnchor, UiKind, create};
    use blockloom_core::ui::UiLength;

    fn scene() -> UiDocument {
        let mut doc = UiDocument::default();
        for kind in [UiKind::Button, UiKind::Label, UiKind::Toggle] {
            doc.apply_edit(&create(&doc, None, kind)).unwrap();
        }
        doc
    }

    #[test]
    fn alignment_uses_anchors_percent_size_and_fx_and_batches_the_moves() {
        let mut doc = scene();
        doc.widgets[0].element.size = [40., 20.];
        doc.widgets[0].element.offset = [10., 5.];
        doc.widgets[1].element.anchor = UiAnchor::Right;
        doc.widgets[1].layout.get_or_insert_default().width = UiLength::Percent(25.);
        doc.widgets[1].fx.offset[0] = 5.;
        doc.widgets[1].element.offset = [-5., 12.];
        let group = group(
            &doc,
            &Tree::new(&doc),
            &Default::default(),
            Rc::from([0, 1]),
        )
        .unwrap();
        group.extent.set(Some([400., 300.]));
        // Visible ranges are 10..50 and 300..400.
        for (op, x) in [
            (Arrange::Start, [10., -295.]),
            (Arrange::Center, [185., -150.]),
            (Arrange::End, [360., -5.]),
        ] {
            let edit = group.edit(&doc, 0, op).unwrap().unwrap();
            if matches!(op, Arrange::Center) {
                assert!(matches!(&edit, UiEdit::Batch { edits } if edits.len() == 2));
            }
            let aligned = doc.with_edit(&edit).unwrap();
            assert_eq!(aligned.widgets[0].element.offset, [x[0], 5.]);
            assert_eq!(aligned.widgets[1].element.offset, [x[1], 12.]);
            assert_eq!(aligned.widgets[2], doc.widgets[2]);
            assert!(group.edit(&aligned, 0, op).unwrap().is_none());
        }
    }

    #[test]
    fn spacing_orders_by_position_and_leaves_the_outer_widgets_in_place() {
        let mut doc = scene();
        for (w, (y, h)) in doc
            .widgets
            .iter_mut()
            .zip([(180., 40.), (0., 20.), (50., 30.)])
        {
            w.element.offset = [37., y];
            w.element.size[1] = h;
        }
        let group = group(
            &doc,
            &Tree::new(&doc),
            &Default::default(),
            Rc::from([0, 1, 2]),
        )
        .unwrap();
        group.extent.set(Some([400., 300.]));
        let edit = group.edit(&doc, 1, Arrange::Space).unwrap().unwrap();
        let spaced = doc.with_edit(&edit).unwrap();
        assert_eq!(spaced.widgets[..2], doc.widgets[..2]);
        assert_eq!(spaced.widgets[2].element.offset, [37., 85.]);
        assert!(group.edit(&spaced, 1, Arrange::Space).unwrap().is_none());
    }

    #[test]
    fn invalid_selections_are_refused_as_a_whole() {
        let mut doc = scene();
        let select = |doc: &UiDocument, flags: &hierarchy::Flags| {
            group(doc, &Tree::new(doc), flags, Rc::from([0, 1]))
        };
        let mut flags = hierarchy::Flags::default();
        flags.locked.insert("button1".into());
        assert!(select(&doc, &flags).is_err());
        flags.locked.clear();
        flags.hidden.insert("label1".into());
        assert!(select(&doc, &flags).is_err());
        flags.hidden.clear();
        doc.widgets[1].fx.rotation = 45.;
        assert!(select(&doc, &flags).is_err());
        doc.widgets[1].fx.rotation = 0.;
        doc.widgets[2].element.kind = UiKind::Canvas;
        doc.widgets[1].element.parent = "toggle1".into();
        assert!(select(&doc, &flags).is_err());
        doc.widgets[0].element.parent = "toggle1".into();
        let siblings = select(&doc, &flags).unwrap();
        assert!(siblings.edit(&doc, 0, Arrange::Start).is_err());
        doc.widgets[2].element.kind = UiKind::VerticalBox;
        assert!(select(&doc, &flags).is_err());
    }
}
