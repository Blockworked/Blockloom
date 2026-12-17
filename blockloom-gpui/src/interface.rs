//! Scene interface authoring. Only complete gestures go to the command worker.
mod arrange;
#[cfg(not(target_arch = "wasm32"))]
mod author;
mod fields;
mod hierarchy;
mod stage;
use blockstitch_gpui::list_scroll::ListScroll;
use hierarchy::{Action, Hierarchy};

use crate::{Editor, sidebar::icon};
#[cfg(not(target_arch = "wasm32"))]
use blockloom_app::Backend;
use blockloom_core::ui::{
    UiAnchor, UiDocument, UiEdit, UiElement, UiKind, UiPlacement, UiTheme, UiWidget,
};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_view::controls::{Control, Field};
use fields::Fields;
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use stage::{Drag, Tree};
use std::{cell::Cell, rc::Rc};

fn edit_request(state: &Value, edit: &UiEdit) -> Value {
    let project = &state["project"];
    json!({
        "revision":state["sync"]["revision"], "edit":edit,
        "folder":state["project_path"], "project":project["id"],
        "scene":project["active_scene"], "source":project["world"]["interface"]
    })
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn dispatch(backend: &Backend, args: Value) -> Result<(), String> {
    match transact(backend, &args["edit"], &args["revision"]) {
        Err(e) if e == "Stale interface revision" || e == "Stale interface transaction" => {
            // An idle save can advance the revision before the next gesture arrives.
            // Retry once only if the source of that gesture is still current.
            let current: Value =
                serde_json::from_str(&backend.state_json()?).map_err(|e| e.to_string())?;
            let project = &current["project"];
            if project.is_null()
                || args["folder"] != current["project_path"]
                || args["project"] != project["id"]
                || args["scene"] != project["active_scene"]
                || args["source"] != project["world"]["interface"]
                || current["sync"]["revision"] != current["sync"]["disk_revision"]
            {
                return Err(e);
            }
            transact(backend, &args["edit"], &current["sync"]["revision"])
        }
        other => other,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn transact(backend: &Backend, edit: &Value, revision: &Value) -> Result<(), String> {
    let token = backend.dispatch("begin_interface_edit", json!({"revision":revision}))?;
    let result = backend
        .dispatch(
            "update_interface_edit",
            json!({
                "token":token, "edit":edit, "patch":true
            }),
        )
        .and_then(|_| backend.dispatch("commit_interface_edit", json!({"token":token})));
    if let Err(error) = result {
        let _ = backend.dispatch("cancel_interface_edit", json!({"token":token}));
        return Err(error);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Interface(Option<Entity<Designer>>);

impl Editor {
    pub(super) fn interface_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.state["running"] == true {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child("Stop the game to edit its interface.")
                .into_any_element();
        }
        let scene = &self.state["project"]["active_scene"];
        if self
            .interface
            .0
            .as_ref()
            .is_some_and(|d| d.read(cx).scene != *scene)
        {
            self.interface = Interface::default();
        }
        let raw = &self.state["project"]["world"]["interface"];
        let designer = self.interface.0.get_or_insert_with(|| {
            let designer = cx.new(|cx| Designer::new(self.kit.clone(), scene.clone(), window, cx));
            cx.subscribe(&designer, |this, _, edit: &UiEdit, cx| {
                this.request("edit_interface", edit_request(&this.state, edit), cx);
            })
            .detach();
            #[cfg(not(target_arch = "wasm32"))]
            cx.subscribe(&designer, |this, _, request: &author::Request, cx| {
                this.request("_gpui_interface", request.0.clone(), cx);
            })
            .detach();
            designer
        });
        if designer.read(cx).source.as_ref() != Some(raw) {
            designer.update(cx, |this, cx| this.sync(raw, cx));
        }
        designer.clone().into_any_element()
    }
}

struct Designer {
    kit: Rc<Kit>,
    focus: FocusHandle,
    source: Option<Value>,
    document: UiDocument,
    tree: Tree,
    hierarchy: Hierarchy,
    scene: Value,
    selected: String,
    fields: Fields,
    inspector_scroll: ScrollHandle,
    search: Entity<StitchControl>,
    query: String,
    area: Size<Pixels>,
    viewport: stage::Viewport,
    frame: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<Drag>,
    problem: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    author: author::Author,
}

impl EventEmitter<UiEdit> for Designer {}

#[derive(Clone)]
struct PaletteDrag(UiKind, Rc<Kit>);

impl Render for PaletteDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(5.))
            .bg(self.1.c("panelRaised"))
            .text_color(self.1.c("text"))
            .child(format!("{:?}", self.0))
    }
}

fn can_parent(w: &UiWidget) -> bool {
    use UiKind::*;
    w.world_actor.is_empty()
        && matches!(
            w.element.kind,
            Panel | Canvas | VerticalBox | HorizontalBox | Grid | WrapBox | SizeBox | List
        )
}

fn create(doc: &UiDocument, selected: Option<&UiWidget>, kind: UiKind) -> UiEdit {
    use UiKind::*;
    let parent = selected.filter(|w| can_parent(w));
    let base = format!("{kind:?}").to_lowercase();
    let id = (1..)
        .map(|n| format!("{base}{n}"))
        .find(|id| !doc.widgets.iter().any(|w| w.element.id == *id))
        .unwrap();
    let name = match kind {
        Label | Button | Toggle => format!("{kind:?}"),
        RichText => "Rich text".into(),
        _ => String::new(),
    };
    let parent_id = parent.map_or("", |w| &w.element.id);
    let offset = if parent.is_some_and(|p| p.element.kind != Canvas) {
        [0.; 2]
    } else {
        let siblings = doc
            .widgets
            .iter()
            .filter(|w| w.element.parent == parent_id)
            .count();
        let step = (siblings % 9) as f32;
        [20. + step * 12., 20. + step * 48.]
    };
    let size = if matches!(
        kind,
        Canvas | Panel | HorizontalBox | VerticalBox | WrapBox | Grid | List | ListView
    ) {
        [320., 216.]
    } else {
        [180., 40.]
    };
    UiEdit::Create {
        widget: Box::new(UiWidget {
            element: UiElement {
                id,
                kind,
                content: name,
                offset,
                size,
                parent: parent_id.into(),
                anchor: UiAnchor::TopLeft,
                ..Default::default()
            },
            ..Default::default()
        }),
    }
}

fn duplicate(doc: &UiDocument, w: &UiWidget, free: bool) -> UiEdit {
    let id = w.element.id.clone();
    let mut new_id = format!("{id}-copy");
    let mut n = 1;
    while doc.widgets.iter().any(|w| w.element.id == new_id) {
        n += 1;
        new_id = format!("{id}-copy{n}");
    }
    UiEdit::Duplicate {
        id,
        new_id,
        offset: free.then(|| w.element.offset.map(|v| v + 16.)),
    }
}

fn title(label: &'static str) -> Div {
    div()
        .flex_none()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(label)
}

impl Designer {
    fn new(kit: Rc<Kit>, scene: Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    enabled: true,
                    placeholder_text: "Find a widget".into(),
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            field.size = Some((186., 30.));
            field.set_accessible_name(Some("Find a widget".into()), cx);
            field
        });
        cx.subscribe(&search, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(text) = event {
                this.query = text.trim().to_lowercase();
                cx.notify();
            }
        })
        .detach();
        Self {
            scene,
            hierarchy: Hierarchy::new(kit.clone(), window, cx),
            kit,
            focus: cx.focus_handle(),
            source: None,
            document: UiDocument::default(),
            tree: Tree::default(),
            selected: String::new(),
            fields: Fields::default(),
            inspector_scroll: ScrollHandle::new(),
            search,
            query: String::new(),
            area: Default::default(),
            viewport: Default::default(),
            frame: Default::default(),
            drag: None,
            problem: None,
            #[cfg(not(target_arch = "wasm32"))]
            author: Default::default(),
        }
    }

    fn sync(&mut self, source: &Value, cx: &mut Context<Self>) {
        self.source = Some(source.clone());
        self.drag = None;
        match if source.is_null() {
            Ok(UiDocument::default())
        } else {
            // The scene saves a tree; the designer edits the flat document
            // it lowers to.
            blockloom_core::ui_tree::UiScreen::deserialize(source)
                .map_err(|e| e.to_string())
                .and_then(|screen| screen.lower())
        } {
            Ok(doc) => {
                self.tree = Tree::new(&doc);
                self.document = doc;
                if self.document.widgets.len() < 2 {
                    self.hierarchy.multiple = false;
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.author.sync(&self.document, cx);
                if !self.tree.indices.contains_key(&self.selected) {
                    self.selected.clear();
                }
                self.hierarchy.flags.retain(&self.tree);
                self.hierarchy
                    .extra
                    .retain(|id| self.tree.indices.contains_key(id));
                if self.selected.is_empty() {
                    self.hierarchy.extra.clear();
                }
                self.refresh_tree();
                self.reveal();
                self.problem = None;
            }
            Err(e) => {
                self.problem = Some(format!(
                    "Cannot read the interface ({e}). Reopen the project."
                ))
            }
        }
        cx.notify();
    }

    fn selected(&self) -> Option<&UiWidget> {
        self.tree
            .indices
            .get(&self.selected)
            .map(|&i| &self.document.widgets[i])
    }

    fn select(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.selected = id;
        self.hierarchy.multiple = false;
        self.hierarchy.extra.clear();
        self.reveal();
        self.drag = None;
        self.problem = None;
        cx.notify();
    }

    fn submit(&mut self, edit: UiEdit, cx: &mut Context<Self>) {
        match self.document.with_edit(&edit) {
            Err(e) => self.problem = Some(e),
            Ok(doc) if doc != self.document => {
                self.problem = None;
                let edits = match &edit {
                    UiEdit::Batch { edits } => edits.as_slice(),
                    _ => std::slice::from_ref(&edit),
                };
                let mut copies = edits.iter().filter_map(|edit| match edit {
                    UiEdit::Duplicate { new_id, .. } => Some(new_id.clone()),
                    _ => None,
                });
                if let Some(first) = copies.next() {
                    self.selected = first;
                    self.hierarchy.extra = copies.collect();
                } else {
                    match edits.first() {
                        Some(UiEdit::Create { widget }) => {
                            self.selected = widget.element.id.clone();
                            self.hierarchy.multiple = false;
                            self.hierarchy.extra.clear();
                            self.hierarchy.flags.unfold(&widget.element.parent);
                        }
                        Some(UiEdit::Rename { id, new_id }) => {
                            self.hierarchy.flags.rename(id, new_id);
                            if self.selected == *id {
                                self.selected = new_id.clone();
                            }
                        }
                        Some(UiEdit::Delete { .. }) => {
                            self.selected.clear();
                            self.hierarchy.multiple = false;
                            self.hierarchy.extra.clear();
                        }
                        _ => {}
                    }
                }
                cx.emit(edit);
            }
            _ => {}
        }
        cx.notify();
    }

    fn action(&self, label: &'static str) -> Stateful<Div> {
        let hover = self.kit.c("hover");
        div()
            .id(label)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .h(px(28.))
            .px_2()
            .rounded(px(5.))
            .cursor_pointer()
            .bg(self.kit.c("panelRaised"))
            .hover(move |s| s.bg(hover))
            .child(label)
    }

    const WIDGET_GROUPS: &[(&str, &[(UiKind, &str, &str)])] = {
        use UiKind::*;
        &[
            (
                "Display",
                &[
                    (Label, "Label", "type"),
                    (RichText, "Rich text", "file-text"),
                    (Image, "Image", "image"),
                    (Progress, "Progress", "sliders-horizontal"),
                    (RadialProgress, "Radial", "circle-dot"),
                    (Tooltip, "Tooltip", "message-square"),
                ],
            ),
            (
                "Controls",
                &[
                    (Button, "Button", "mouse-pointer-click"),
                    (Toggle, "Toggle", "toggle-left"),
                    (Slider, "Slider", "sliders-horizontal"),
                    (Input, "Input", "text-cursor-input"),
                    (Select, "Select", "chevron-down"),
                    (Tabs, "Tabs", "panels-top-left"),
                    (Scrollbar, "Scrollbar", "move"),
                    (List, "List", "list"),
                    (ListView, "List view", "list-ordered"),
                ],
            ),
            (
                "Containers",
                &[
                    (Panel, "Panel", "square"),
                    (Canvas, "Canvas", "square-dashed"),
                    (VerticalBox, "Column", "layout-panel-top"),
                    (HorizontalBox, "Row", "panel-left"),
                    (Grid, "Grid", "layout-grid"),
                    (WrapBox, "Wrap", "boxes"),
                    (SizeBox, "Size box", "maximize"),
                    (Spacer, "Spacer", "move"),
                ],
            ),
        ]
    };

    fn palette(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut list = div()
            .id("widget-palette")
            .flex()
            .flex_col()
            .gap_1()
            .list_scroll_y(window, cx)
            .min_h_0()
            .flex_1();
        let hover = self.kit.c("hover");
        let mut matches = 0;
        for &(group, items) in Self::WIDGET_GROUPS {
            let mut tiles = div().flex_none().flex().flex_wrap().gap_1();
            let before = matches;
            for &(kind, name, glyph) in items {
                if !self.query.is_empty()
                    && !name.to_lowercase().contains(&self.query)
                    && !format!("{kind:?}").to_lowercase().contains(&self.query)
                {
                    continue;
                }
                matches += 1;
                tiles = tiles.child(
                    div()
                        .id(("add-widget", kind.index()))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .w(px(91.))
                        .h(px(28.))
                        .rounded(px(5.))
                        .bg(self.kit.c("panelRaised"))
                        .hover(move |s| s.bg(hover))
                        .gap_1()
                        .pl_1p5()
                        .child(icon(&self.kit, glyph))
                        .child(name)
                        .on_drag(PaletteDrag(kind, self.kit.clone()), |drag, _, _, cx| {
                            cx.new(|_| drag.clone())
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus.focus(window, cx);
                            this.submit(create(&this.document, this.selected(), kind), cx);
                        })),
                );
            }
            if matches > before {
                list = list.child(title(group).mt_1()).child(tiles);
            }
        }
        if matches == 0 {
            list = list.child(
                div()
                    .text_color(self.kit.c("textDim"))
                    .child("No matching widgets"),
            );
        }
        div()
            .flex_none()
            .w(px(206.))
            .h_full()
            .flex()
            .flex_col()
            .p(px(10.))
            .gap_2()
            .bg(self.kit.c("panel"))
            .child(self.search.clone())
            .child(list)
            .child(
                title("Hierarchy")
                    .border_t_1()
                    .border_color(self.kit.c("borderSoft"))
                    .pt_2(),
            )
            .child(self.hierarchy(window, cx))
    }

    fn commands(&self, cx: &Context<Self>) -> Div {
        let mut bar = div().flex().gap_1().flex_wrap().flex_none();
        let Some(w) = self.selected() else { return bar };
        if !w.world_actor.is_empty() {
            return bar;
        }
        let id = &w.element.id;
        let siblings = self
            .document
            .widgets
            .iter()
            .filter(|other| other.element.parent == w.element.parent);
        let index = siblings
            .clone()
            .position(|other| &other.element.id == id)
            .unwrap();
        let mut commands = Vec::new();
        if index > 0 {
            commands.push((
                "Earlier",
                UiEdit::Reorder {
                    id: id.clone(),
                    index: index - 1,
                },
            ));
        }
        if index + 1 < siblings.count() {
            commands.push((
                "Later",
                UiEdit::Reorder {
                    id: id.clone(),
                    index: index + 1,
                },
            ));
        }
        if !w.element.parent.is_empty() {
            commands.push((
                "Move to scene",
                UiEdit::Reparent {
                    id: id.clone(),
                    parent: String::new(),
                    placement: UiPlacement::Free {
                        offset: [20., 20.],
                        size: w.element.size.map(|n| n.max(1.)),
                    },
                },
            ));
        }
        if !self.hierarchy.extra.is_empty() {
            commands.clear();
        }
        for (name, edit) in commands {
            bar = bar.child(
                self.action(name)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.submit(edit.clone(), cx);
                    })),
            );
        }
        for (name, action) in [("Duplicate", Action::Duplicate), ("Delete", Action::Delete)] {
            bar = bar.child(
                self.action(name)
                    .when(name == "Delete", |s| s.text_color(self.kit.c("danger")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.selected_action(action, cx);
                    })),
            );
        }
        bar
    }

    fn keys(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let tree = self.hierarchy.focus.is_focused(window);
        if key.key == "tab" {
            if key.modifiers.shift {
                window.focus_prev(cx)
            } else {
                window.focus_next(cx)
            }
        } else if !self.focus.is_focused(window) && !tree {
            return;
        } else if key.key == "escape" {
            if self.drag.take().is_none() {
                self.select(String::new(), window, cx);
            }
            cx.notify();
        } else if tree && self.tree_key(&key.key, window, cx) {
            cx.stop_propagation();
            return;
        } else if self.selected().is_some()
            && self.drag.is_none()
            && (!tree || self.selected_row().is_some())
        {
            let step = if key.modifiers.shift { 10. } else { 1. };
            let action = match key.key.as_str() {
                "delete" if !event.is_held => Action::Delete,
                "d" if !event.is_held && (key.modifiers.control || key.modifiers.platform) => {
                    Action::Duplicate
                }
                "up" => Action::Nudge([0., -step]),
                "down" => Action::Nudge([0., step]),
                "left" => Action::Nudge([-step, 0.]),
                "right" => Action::Nudge([step, 0.]),
                _ => return,
            };
            self.selected_action(action, cx);
        } else {
            return;
        }
        cx.stop_propagation();
    }
}

impl Render for Designer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let group = self.arrangement();
        #[cfg(not(target_arch = "wasm32"))]
        let inspector = self
            .author_panel(window, cx)
            .unwrap_or_else(|| self.inspector(&group, window, cx));
        #[cfg(target_arch = "wasm32")]
        let inspector = self.inspector(&group, window, cx);
        let mut center = div()
            .flex()
            .flex_col()
            .h_full()
            .min_w_0()
            .flex_1()
            .p_3()
            .gap_2();
        let [w, h] = self.document.reference_size;
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .child(title("Scene layout").flex_1())
            .when(self.viewport.changed(), |header| {
                header.child(self.action("Fit").on_click(cx.listener(|this, _, _, cx| {
                    this.viewport = Default::default();
                    this.drag = None;
                    cx.notify();
                })))
            });
        #[cfg(not(target_arch = "wasm32"))]
        let header = self.author_header(header, cx);
        center = center.child(
            header.child(
                div()
                    .text_color(self.kit.c("textDim"))
                    .child(format!("{w} × {h}")),
            ),
        );
        center = center.child(self.stage(group.ok(), cx));
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(lanes) = self.timeline_lanes(window, cx) {
            center = center.child(lanes);
        }
        if let Some(problem) = &self.problem {
            center = center.child(
                div()
                    .flex_none()
                    .text_color(self.kit.c("danger"))
                    .child(problem.clone()),
            );
        }
        div()
            .id("interface-designer")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .text_size(px(12.))
            .on_key_down(cx.listener(Self::keys))
            .child(self.palette(window, cx))
            .child(center)
            .child(inspector)
    }
}

#[cfg(test)]
mod tests;
