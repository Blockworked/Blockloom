//! Editor-only widget tree state. Folding and visibility never change the saved interface.
use super::{Designer, Tree, UiDocument, UiEdit, UiWidget, duplicate};
use crate::frame::icon;
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use std::{collections::HashSet, rc::Rc};

#[derive(Default)]
pub(super) struct Flags {
    pub(super) folded: HashSet<String>,
    pub hidden: HashSet<String>,
    pub locked: HashSet<String>,
}

fn matches_query(w: &UiWidget, query: &str) -> bool {
    query.is_empty()
        || w.element.id.to_lowercase().contains(query)
        || w.element.content.to_lowercase().contains(query)
}

impl Flags {
    pub fn unfold(&mut self, id: &str) {
        self.folded.remove(id);
    }

    pub fn retain(&mut self, tree: &Tree) {
        for set in [&mut self.folded, &mut self.hidden, &mut self.locked] {
            set.retain(|id| tree.indices.contains_key(id));
        }
    }

    pub fn rename(&mut self, old: &str, new: &str) {
        for set in [&mut self.folded, &mut self.hidden, &mut self.locked] {
            if set.remove(old) {
                set.insert(new.to_owned());
            }
        }
    }

    // Indices into the depth-first list. A search temporarily opens matching branches.
    pub(super) fn visible(&self, tree: &Tree, doc: &UiDocument, query: &str) -> Vec<usize> {
        let mut keep = HashSet::new();
        if !query.is_empty() {
            for w in &doc.widgets {
                let e = &w.element;
                if !matches_query(w, query) {
                    continue;
                }
                let mut id = e.id.as_str();
                while let Some(&i) = tree.indices.get(id) {
                    if !keep.insert(i) {
                        break;
                    }
                    id = &doc.widgets[i].element.parent;
                }
            }
        }
        let mut visible = Vec::new();
        let mut skip = usize::MAX;
        for (i, row) in tree.rows.iter().enumerate() {
            if row.depth >= skip || (!query.is_empty() && !keep.contains(&row.index)) {
                continue;
            }
            visible.push(i);
            skip = if query.is_empty() && self.folded.contains(&doc.widgets[row.index].element.id) {
                row.depth + 1
            } else {
                usize::MAX
            };
        }
        visible
    }
}

pub(super) struct Hierarchy {
    pub flags: Flags,
    pub focus: FocusHandle,
    pub extra: HashSet<String>,
    pub multiple: bool,
    scroll: UniformListScrollHandle,
    filter: Entity<StitchControl>,
    query: String,
    visible: Vec<usize>,
}

impl Hierarchy {
    pub fn new(kit: Rc<Kit>, window: &mut Window, cx: &mut Context<Designer>) -> Self {
        let filter = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    enabled: true,
                    placeholder_text: "Search hierarchy".into(),
                    ..Default::default()
                }),
                kit,
                window,
                cx,
            );
            field.size = Some((186., 28.));
            field.set_accessible_name(Some("Search widget IDs and content".into()), cx);
            field
        });
        cx.subscribe_in(
            &filter,
            window,
            |this, _, event: &ControlEvent, window, cx| match event {
                ControlEvent::Edited(text) => {
                    this.hierarchy.query = text.trim().to_lowercase();
                    this.refresh_tree();
                    this.hierarchy.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
                ControlEvent::Accepted => {
                    if let Some(at) = (0..this.hierarchy.visible.len())
                        .find(|&at| matches_query(this.widget_at(at), &this.hierarchy.query))
                    {
                        this.pick_row(at, false, window, cx);
                    }
                }
                _ => {}
            },
        )
        .detach();
        Self {
            flags: Flags::default(),
            focus: cx.focus_handle(),
            extra: HashSet::new(),
            multiple: false,
            filter,
            query: String::new(),
            visible: Vec::new(),
            scroll: UniformListScrollHandle::new(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Duplicate,
    Delete,
    Nudge([f32; 2]),
}

pub(super) fn batch(mut edits: Vec<UiEdit>) -> Option<UiEdit> {
    match edits.len() {
        0 => None,
        1 => edits.pop(),
        _ => Some(UiEdit::Batch { edits }),
    }
}

// A selected container already carries all of its children.
pub(super) fn selection_roots<'a>(
    doc: &'a UiDocument,
    tree: &'a Tree,
    primary: &'a str,
    extra: &'a HashSet<String>,
) -> impl Iterator<Item = usize> + 'a {
    let mut skip = usize::MAX;
    tree.rows.iter().filter_map(move |row| {
        if row.depth >= skip {
            return None;
        }
        skip = usize::MAX;
        let id = &doc.widgets[row.index].element.id;
        if id != primary && !extra.contains(id) {
            return None;
        }
        skip = row.depth + 1;
        Some(row.index)
    })
}

pub(super) fn selection_edit(
    action: Action,
    doc: &UiDocument,
    tree: &Tree,
    primary: &str,
    extra: &HashSet<String>,
    flags: &Flags,
) -> Option<UiEdit> {
    let mut edits = Vec::new();
    for index in selection_roots(doc, tree, primary, extra) {
        let w = &doc.widgets[index];
        let id = &w.element.id;
        if !w.world_actor.is_empty() {
            return None;
        }
        let edit = match action {
            Action::Duplicate => duplicate(doc, w, tree.free(w)),
            Action::Delete => UiEdit::Delete { id: id.clone() },
            Action::Nudge([x, y]) => {
                if !tree.free(w) || flags.locked.contains(id) {
                    return None;
                }
                let [left, top] = w.element.offset;
                UiEdit::Move {
                    id: id.clone(),
                    offset: [left + x, top + y],
                }
            }
        };
        edits.push(edit);
    }
    batch(edits)
}

impl Designer {
    pub(super) fn selected_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Some(edit) = selection_edit(
            action,
            &self.document,
            &self.tree,
            &self.selected,
            &self.hierarchy.extra,
            &self.hierarchy.flags,
        ) {
            self.submit(edit, cx);
        }
    }

    pub(super) fn picked(&self, id: &str) -> bool {
        self.selected == id || self.hierarchy.extra.contains(id)
    }

    pub(super) fn toggle_selection(&mut self, id: &str) {
        if self.selected == id {
            self.selected = self
                .tree
                .rows
                .iter()
                .map(|r| &self.document.widgets[r.index].element.id)
                .find(|id| self.hierarchy.extra.remove(*id))
                .cloned()
                .unwrap_or_default();
        } else if self.selected.is_empty() {
            self.selected = id.to_owned();
        } else if !self.hierarchy.extra.remove(id) {
            self.hierarchy.extra.insert(id.to_owned());
        }
    }

    pub(super) fn refresh_tree(&mut self) {
        self.hierarchy.visible =
            self.hierarchy
                .flags
                .visible(&self.tree, &self.document, &self.hierarchy.query);
    }

    pub(super) fn reveal(&mut self) {
        if let Some(at) = self.selected_row() {
            self.hierarchy
                .scroll
                .scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    fn widget_at(&self, at: usize) -> &UiWidget {
        &self.document.widgets[self.tree.rows[self.hierarchy.visible[at]].index]
    }

    pub(super) fn selected_row(&self) -> Option<usize> {
        let selected = self.tree.indices.get(&self.selected)?;
        self.hierarchy
            .visible
            .iter()
            .position(|&i| self.tree.rows[i].index == *selected)
    }

    fn pick_row(&mut self, at: usize, toggle: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.widget_at(at).element.id.clone();
        if toggle {
            self.toggle_selection(&id);
        } else {
            self.hierarchy.extra.clear();
            self.selected = id;
        }
        self.hierarchy.focus.focus(window, cx);
        self.hierarchy
            .scroll
            .scroll_to_item(at, ScrollStrategy::Nearest);
        self.drag = None;
        self.problem = None;
        cx.notify();
    }

    fn fold(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.hierarchy.flags.folded.remove(id) {
            self.hierarchy.flags.folded.insert(id.into());
        }
        self.refresh_tree();
        cx.notify();
    }

    pub(super) fn tree_key(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(last) = self.hierarchy.visible.len().checked_sub(1) else {
            return false;
        };
        let at = self.selected_row();
        match key {
            "up" | "down" | "home" | "end" => {
                let next = match key {
                    "home" => 0,
                    "end" => last,
                    "up" => at.unwrap_or(0).saturating_sub(1),
                    _ => at.map_or(0, |at| (at + 1).min(last)),
                };
                self.pick_row(next, false, window, cx);
            }
            "left" | "right" if at.is_some() => {
                let at = at.unwrap();
                let row = &self.tree.rows[self.hierarchy.visible[at]];
                let id = self.selected.clone();
                let closed = self.hierarchy.flags.folded.contains(&id);
                if row.branch && self.hierarchy.query.is_empty() && (key == "right") == closed {
                    self.fold(&id, cx);
                } else if key == "left" && row.depth > 0 {
                    let parent = self.widget_at(at).element.parent.clone();
                    if let Some(pos) = (0..at)
                        .rev()
                        .find(|&i| self.widget_at(i).element.id == parent)
                    {
                        self.pick_row(pos, false, window, cx);
                    }
                } else if key == "right" && at < last && self.widget_at(at + 1).element.parent == id
                {
                    self.pick_row(at + 1, false, window, cx);
                }
            }
            "f2" if at.is_some() => self.rename_from_tree(window, cx),
            _ => return false,
        }
        true
    }

    fn tree_row(&self, at: usize, cx: &Context<Self>) -> Stateful<Div> {
        let row = &self.tree.rows[self.hierarchy.visible[at]];
        let w = self.widget_at(at);
        let id = &w.element.id;
        let flags = &self.hierarchy.flags;
        let folded = self.hierarchy.query.is_empty() && flags.folded.contains(id);
        let hidden = flags.hidden.contains(id);
        let locked = flags.locked.contains(id);
        let picked = self.picked(id);
        let glyph = Self::WIDGET_GROUPS
            .iter()
            .flat_map(|(_, items)| items.iter())
            .find(|(kind, _, _)| *kind == w.element.kind)
            .map_or("square", |(_, _, glyph)| *glyph);
        let hover = self.kit.c("hover");
        let button = |kind: &'static str, label: &str, glyph: &str, tone: &str| {
            div()
                .id((kind, row.index))
                .role(Role::Button)
                .aria_label(format!("{label} {id}"))
                .flex_none()
                .size(px(21.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(move |s| s.bg(hover))
                .child(icon(&self.kit, glyph, 14., tone))
        };
        let fold_id = id.clone();
        let hide_id = id.clone();
        let lock_id = id.clone();
        div()
            .id(("interface-row", row.index))
            .role(Role::TreeItem)
            .aria_label(format!("{id} ({:?})", w.element.kind))
            .aria_level(row.depth + 1)
            .aria_selected(picked)
            .when(row.branch, |s| s.aria_expanded(!folded))
            .w_full()
            .h(px(28.))
            .flex()
            .items_center()
            .pl(px(2. + row.depth.min(5) as f32 * 10.))
            .pr(px(2.))
            .rounded(px(5.))
            .cursor_pointer()
            .when(picked, |s| s.bg(self.kit.c("selection")))
            .when(!picked, |s| s.hover(move |s| s.bg(hover)))
            .when_else(
                row.branch && self.hierarchy.query.is_empty(),
                |s| {
                    s.child(
                        button(
                            "fold-widget",
                            if folded { "Expand" } else { "Collapse" },
                            if folded {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            "textDim",
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.hierarchy.focus.focus(window, cx);
                                this.fold(&fold_id, cx);
                            },
                        )),
                    )
                },
                |s| s.child(div().w(px(21.)).flex_none()),
            )
            .child(
                div()
                    .flex_none()
                    .mr_1()
                    .child(icon(&self.kit, glyph, 14., "textDim")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(hidden, |s| s.text_color(self.kit.c("textDim")))
                    .child(id.clone()),
            )
            .child(
                button(
                    "hide-widget",
                    if hidden { "Show" } else { "Hide" },
                    if hidden { "eye-off" } else { "eye" },
                    if hidden { "accent" } else { "textDim" },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !this.hierarchy.flags.hidden.remove(&hide_id) {
                        this.hierarchy.flags.hidden.insert(hide_id.clone());
                    }
                    this.drag = None;
                    cx.notify();
                })),
            )
            .child(
                button(
                    "lock-widget",
                    if locked { "Unlock" } else { "Lock" },
                    if locked { "lock" } else { "lock-open" },
                    if locked { "accent" } else { "textDim" },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !this.hierarchy.flags.locked.remove(&lock_id) {
                        this.hierarchy.flags.locked.insert(lock_id.clone());
                    }
                    this.drag = None;
                    cx.notify();
                })),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let m = event.modifiers();
                let toggle = this.hierarchy.multiple || m.shift || m.control || m.platform;
                this.pick_row(at, toggle, window, cx);
                if !toggle && event.click_count() == 2 {
                    this.rename_from_tree(window, cx);
                }
            }))
    }

    pub(super) fn hierarchy(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let hover = self.kit.c("hover");
        let count = self.hierarchy.visible.len();
        let scene = div()
            .id("interface-root")
            .flex_none()
            .px_2()
            .py_1()
            .rounded(px(5.))
            .cursor_pointer()
            .when(self.selected.is_empty(), |s| s.bg(self.kit.c("selection")))
            .hover(move |s| s.bg(hover))
            .child("Scene")
            .on_click(cx.listener(|this, _, window, cx| {
                this.select(String::new(), window, cx);
                this.hierarchy.focus.focus(window, cx);
            }));
        #[cfg(target_arch = "wasm32")]
        let scene = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(scene.flex_1())
            .when(self.document.widgets.len() > 1, |row| {
                let active = self.hierarchy.multiple;
                let label = if active {
                    "Done selecting"
                } else {
                    "Select multiple"
                };
                row.child(
                    self.action(label)
                        .role(Role::Button)
                        .aria_label(label)
                        .when(active, |s| s.bg(self.kit.c("selection")))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.hierarchy.multiple = !this.hierarchy.multiple;
                            this.focus.focus(window, cx);
                            this.drag = None;
                            this.problem = None;
                            cx.notify();
                        })),
                )
            });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_1()
            .min_h(px(105.))
            .h(relative(0.35))
            .child(self.hierarchy.filter.clone())
            .child(scene)
            .child(
                div()
                    .id("widget-tree")
                    .role(Role::Tree)
                    .aria_label("Widget hierarchy")
                    .track_focus(&self.hierarchy.focus)
                    .tab_index(0)
                    .w_full()
                    .min_h_0()
                    .flex_1()
                    .when(count == 0, |s| {
                        s.child(div().text_color(self.kit.c("textDim")).px_2().child(
                            if self.hierarchy.query.is_empty() {
                                "No widgets yet"
                            } else {
                                "No matching widgets"
                            },
                        ))
                    })
                    .when(count > 0, |s| {
                        s.child(
                            blockstitch_gpui::list_scroll::vertical_list(
                                uniform_list(
                                    "widget-rows",
                                    count,
                                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                        range.map(|i| this.tree_row(i, cx)).collect()
                                    }),
                                ),
                                &self.hierarchy.scroll,
                                window,
                                cx,
                            )
                            .size_full(),
                        )
                    }),
            )
    }
}
