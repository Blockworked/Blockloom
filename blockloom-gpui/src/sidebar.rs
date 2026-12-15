//! The actor tree has its own search and scrolling state, separate from the canvas.
mod inspector;

use crate::backend::Command;
use blockstitch_gpui::{
    color,
    controls::{ControlEvent, Kit, StitchControl},
    paint_list,
};
use blockstitch_view::{
    controls::{Combo, Control, Field},
    scene::Item,
};
use gpui::{prelude::*, *};
use inspector::Inspector;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};

pub const WIDTH: f32 = 224.;

struct Actor {
    id: String,
    name: String,
    terms: String,
    parent: Option<String>,
    swatch: Hsla,
    round: bool,
}

impl Actor {
    fn read(a: &Value) -> Self {
        let name = a["name"].as_str().unwrap_or_default().to_owned();
        let mut terms = name.to_lowercase();
        let mut parent = None;
        let mut visual = &Value::Null;
        for c in a["components"].as_array().into_iter().flatten() {
            if let Some(kind) = c["component"].as_str() {
                terms.push('\n');
                terms.push_str(&kind.to_lowercase());
                match kind {
                    "Parent" => parent = c["parent"].as_str().map(str::to_owned),
                    "Look" => visual = &c["visual"],
                    _ => {}
                }
            }
        }
        Self {
            id: a["id"].as_str().unwrap_or_default().to_owned(),
            name,
            terms,
            parent,
            swatch: color(visual["color"].as_str().unwrap_or("#8e8e93"), 1.),
            round: matches!(visual["shape"].as_str(), Some("Circle" | "Sphere")),
        }
    }
}

#[derive(Debug, PartialEq)]
struct Row {
    index: usize,
    depth: usize,
    branch: bool,
}

fn rows(actors: &[Actor], query: &str, collapsed: &HashSet<String>) -> Vec<Row> {
    let query = query.trim().to_lowercase();
    if !query.is_empty() {
        return actors
            .iter()
            .enumerate()
            .filter(|(_, a)| a.terms.contains(&query))
            .map(|(index, _)| Row {
                index,
                depth: 0,
                branch: false,
            })
            .collect();
    }
    let ids = actors
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id.as_str(), i))
        .collect::<HashMap<_, _>>();
    let mut children = vec![Vec::new(); actors.len()];
    let mut stack = Vec::new();
    for (index, a) in actors.iter().enumerate() {
        if let Some(parent) = a.parent.as_deref().and_then(|id| ids.get(id)) {
            children[*parent].push(index);
        } else {
            stack.push((index, 0));
        }
    }
    stack.reverse();
    let mut visible = Vec::with_capacity(actors.len());
    while let Some((index, depth)) = stack.pop() {
        let kids = &children[index];
        visible.push(Row {
            index,
            depth,
            branch: !kids.is_empty(),
        });
        if !collapsed.contains(&actors[index].id) {
            stack.extend(kids.iter().rev().map(|i| (*i, depth + 1)));
        }
    }
    visible
}

pub fn icon(kit: &Kit, name: &str) -> impl IntoElement {
    let item = Item::Icon {
        x: 0.,
        y: 0.,
        w: 15.,
        h: 15.,
        name: name.into(),
        body: kit.icons.body(name).into(),
        color: kit.painter().c("text"),
        stroke_width: 2.,
        filled: false,
        opacity: 1.,
        rotation: 0.,
    };
    canvas(
        |_, _, _| (),
        move |b, _, window, cx| paint_list(std::slice::from_ref(&item), b.origin, window, cx),
    )
    .size(px(15.))
    .flex_none()
}

fn shapes(three_d: bool) -> &'static [(&'static str, &'static str)] {
    if three_d {
        &[
            ("Box", "Cuboid"),
            ("Sphere", "Sphere"),
            ("Capsule", "Capsule"),
            ("Ground plane", "Plane"),
            ("Model", "Model"),
            ("Tilemap", "Tilemap"),
        ]
    } else {
        &[
            ("Square", "Rect"),
            ("Ball", "Circle"),
            ("Image", "Image"),
            ("Tilemap", "Tilemap"),
        ]
    }
}

#[derive(Clone)]
struct DraggedActor {
    id: String,
    name: String,
    kit: Rc<Kit>,
}
impl Render for DraggedActor {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(self.kit.c("panelRaised"))
            .text_color(self.kit.c("text"))
            .rounded(px(6.))
            .px_3()
            .py_1()
            .child(self.name.clone())
    }
}

#[derive(Clone, Copy)]
enum DropAt {
    Before,
    Inside,
    After,
}

// A row's middle half nests an actor. The edges change sibling order.
fn destination(
    actors: &[Actor],
    dragged: &str,
    target: usize,
    position: DropAt,
) -> Option<(String, String)> {
    let row = actors.get(target)?;
    if row.id == dragged {
        return None;
    }
    let parent = match position {
        DropAt::Inside => row.id.as_str(),
        _ => row.parent.as_deref().unwrap_or_default(),
    };
    let before = match position {
        DropAt::Inside => "",
        DropAt::Before => &row.id,
        DropAt::After => actors[target + 1..]
            .iter()
            .find(|a| a.parent == row.parent)
            .map_or("", |a| a.id.as_str()),
    };
    if before == dragged {
        return None;
    }
    let mut ancestor = Some(parent).filter(|id| !id.is_empty());
    if ancestor.is_some() {
        let parents = actors
            .iter()
            .map(|a| (a.id.as_str(), a.parent.as_deref()))
            .collect::<HashMap<_, _>>();
        for _ in 0..actors.len() {
            let Some(id) = ancestor else { break };
            if id == dragged {
                return None;
            }
            ancestor = parents.get(id).copied().flatten();
        }
        if ancestor.is_some() {
            return None;
        }
    }
    Some((parent.to_owned(), before.to_owned()))
}

pub struct Actors {
    kit: Rc<Kit>,
    actors: Vec<Actor>,
    collapsed: HashSet<String>,
    visible: Vec<Row>,
    selected: Option<String>,
    selected_row: Option<usize>,
    query: String,
    search: Entity<StitchControl>,
    add: Entity<StitchControl>,
    scroll: UniformListScrollHandle,
    three_d: bool,
    inspector: Inspector,
}

impl EventEmitter<Command> for Actors {}

impl Actors {
    pub fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        let size = Some((width - 16., 28.));
        if self.search.read(cx).size != size {
            self.inspector.resize(width - 16., cx);
            self.search.update(cx, |field, cx| {
                field.size = size;
                cx.notify();
            });
            cx.notify();
        }
    }

    pub fn new(kit: Rc<Kit>, three_d: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    placeholder_text: "Find actor or component".into(),
                    enabled: true,
                    font_size: Some(12.),
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            field.size = Some((f64::from(WIDTH) - 16., 28.));
            field.set_accessible_name(Some("Find actor or component".into()), cx);
            field
        });
        cx.subscribe(&search, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(text) = event {
                this.query = text.clone();
                this.refresh();
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        let add = cx.new(|cx| {
            let combo = Combo {
                model: shapes(three_d)
                    .iter()
                    .map(|(label, _)| label.to_string())
                    .collect(),
                current_index: usize::MAX,
                enabled: true,
                placeholder_text: "Add".into(),
                ..Default::default()
            };
            let mut add = StitchControl::new(Control::Combo(combo), kit.clone(), window, cx);
            add.size = Some((100., 28.));
            add.set_accessible_name(Some("Add actor".into()), cx);
            add
        });
        cx.subscribe(&add, |this, add, event: &ControlEvent, cx| {
            if let ControlEvent::Selected(index) = event
                && let Some((_, shape)) = shapes(this.three_d).get(*index)
            {
                add.update(cx, |add, cx| {
                    if let Control::Combo(combo) = &mut add.control {
                        combo.current_index = usize::MAX;
                    }
                    cx.notify();
                });
                this.clear_search(cx);
                cx.emit(("add_actor", json!({"shape":shape})));
            }
        })
        .detach();
        Self {
            inspector: Inspector::new(&kit, three_d, window, cx),
            kit,
            actors: vec![],
            collapsed: HashSet::new(),
            visible: vec![],
            selected: None,
            selected_row: None,
            query: String::new(),
            search,
            add,
            scroll: UniformListScrollHandle::new(),
            three_d,
        }
    }
    fn clear_search(&mut self, cx: &mut Context<Self>) {
        if !self.query.is_empty() {
            self.query.clear();
            self.search.update(cx, |field, cx| field.set_text("", cx));
            self.refresh();
            cx.notify();
        }
    }
    fn refresh(&mut self) {
        self.visible = rows(&self.actors, &self.query, &self.collapsed);
        self.find_selection();
    }

    fn find_selection(&mut self) {
        self.selected_row = self.selected.as_ref().and_then(|id| {
            self.visible
                .iter()
                .position(|row| self.actors[row.index].id == *id)
        });
    }
    pub fn sync(&mut self, state: &Value, changed: bool, cx: &mut Context<Self>) {
        let selection = state["selected_actor"].as_str();
        let selection_changed = self.selected.as_deref() != selection;
        if selection_changed {
            self.selected = selection.map(str::to_owned);
        }
        if changed {
            self.actors = state["project"]["actors"]
                .as_array()
                .into_iter()
                .flatten()
                .map(Actor::read)
                .collect();
            self.refresh();
        } else if selection_changed {
            self.find_selection();
        } else {
            return;
        }
        self.inspector.sync(state, cx);
        if selection_changed && let Some(i) = self.selected_row {
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn row(&self, idx: usize, cx: &Context<Self>) -> Stateful<Div> {
        let row = &self.visible[idx];
        let actor = &self.actors[row.index];
        let id = actor.id.clone();
        let selected = self.selected_row == Some(idx);
        let kit = &self.kit;
        let mut branch = div()
            .id(("toggle", idx))
            .size(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center();
        if row.branch {
            let actor_id = id.clone();
            branch = branch
                .child(icon(
                    kit,
                    if self.collapsed.contains(&id) {
                        "chevron-right"
                    } else {
                        "chevron-down"
                    },
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !this.collapsed.remove(&actor_id) {
                        this.collapsed.insert(actor_id.clone());
                    }
                    this.refresh();
                    cx.notify();
                }));
        }
        let hover = kit.c("hover");
        let accent = kit.c("accent");
        let target = row.index;
        let zone = |position: DropAt, y: f32, h: f32| {
            div()
                .absolute()
                .left_0()
                .top(px(y))
                .w_full()
                .h(px(h))
                .drag_over::<DraggedActor>(move |s, _, _, _| {
                    let s = s.border_color(accent);
                    match position {
                        DropAt::Before => s.border_t_2(),
                        DropAt::After => s.border_b_2(),
                        DropAt::Inside => s.border_2().rounded(px(6.)),
                    }
                })
                .on_drop(cx.listener(move |this, drag: &DraggedActor, _, cx| {
                    if let Some((parent, before)) =
                        destination(&this.actors, &drag.id, target, position)
                    {
                        this.collapsed.remove(&parent);
                        cx.emit((
                            "move_actor",
                            json!({"actorId":drag.id,"parent":parent,"before":before}),
                        ));
                    }
                }))
        };
        div()
            .id(("actor", idx))
            .relative()
            .on_drag(
                DraggedActor {
                    id: id.clone(),
                    name: actor.name.clone(),
                    kit: kit.clone(),
                },
                |drag, _, _, cx| cx.new(|_| drag.clone()),
            )
            .w_full()
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .pl(px(4. + row.depth.min(6) as f32 * 16.))
            .pr_2()
            .cursor_pointer()
            .when(selected, |r| r.bg(kit.c("selection")))
            .when(!selected, |r| r.hover(move |s| s.bg(hover)))
            .child(branch)
            .child(
                div()
                    .size(px(14.))
                    .flex_none()
                    .rounded(px(if actor.round { 7. } else { 3. }))
                    .bg(actor.swatch)
                    .border_1()
                    .border_color(kit.c("border")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(actor.name.clone()),
            )
            .when(cx.has_active_drag(), |row| {
                row.child(zone(DropAt::Before, 0., 8.))
                    .child(zone(DropAt::Inside, 8., 16.))
                    .child(zone(DropAt::After, 24., 8.))
            })
            .on_click(
                cx.listener(move |_, _, _, cx| cx.emit(("select_actor", json!({"actorId":id})))),
            )
    }
}

impl Render for Actors {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let mut panel = div()
            .flex()
            .flex_col()
            .h_full()
            .w_full()
            .flex_none()
            .p_2()
            .gap_2()
            .bg(kit.c("panel"))
            .text_size(px(13.))
            .child(self.search.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Actors"))
                    .child(self.add.clone()),
            );
        if self.visible.is_empty() {
            panel = panel.child(div().flex_1().p_2().text_color(kit.c("textDim")).child(
                if self.query.trim().is_empty() {
                    "No actors in this scene"
                } else {
                    "No matching actors"
                },
            ));
        } else {
            panel = panel.child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .on_drop(cx.listener(|_, drag: &DraggedActor, _, cx| {
                        cx.emit((
                            "move_actor",
                            json!({"actorId":drag.id,"parent":"","before":""}),
                        ))
                    }))
                    .child(
                        uniform_list(
                            "actors",
                            self.visible.len(),
                            cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                range.map(|idx| this.row(idx, cx)).collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full(),
                    ),
            );
        }
        if let Some(row) = self.selected_row {
            let actor = &self.actors[self.visible[row].index];
            let id = &actor.id;
            let hover = kit.c("hover");
            let action = |label: &'static str, cmd: &'static str| {
                let id = id.clone();
                let name = actor.name.clone();
                div()
                    .id(label)
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .h(px(29.))
                    .cursor_pointer()
                    .bg(kit.c("panelRaised"))
                    .hover(move |s| s.bg(hover))
                    .when(label == "Delete", |s| s.text_color(kit.c("danger")))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut args = json!({"actorId":id});
                        if cmd == "duplicate_actor" {
                            this.clear_search(cx);
                        } else {
                            args["name"] = json!(name);
                        }
                        cx.emit((cmd, args));
                    }))
            };
            panel = panel.child(
                div()
                    .flex()
                    .gap_1()
                    .child(action("Rename", "rename_actor"))
                    .child(action("Duplicate", "duplicate_actor"))
                    .child(action("Delete", "remove_actor")),
            );
        }
        self.inspector.append_to(panel, &self.kit, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{Actor, HashSet, Row, json, rows};

    #[test]
    fn filtering_finds_children_by_name_or_component_under_closed_parents() {
        let actors=[
            json!({"id":"a","name":"Terrain"}),
            json!({"id":"b","name":"House","components":[{"component":"Parent","parent":"a"}]}),
            json!({"id":"c","name":"Lamp","components":[{"component":"Parent","parent":"b"},{"component":"SpotLight"}]}),
            json!({"id":"d","name":"Sky","components":[{"component":"Parent","parent":"absent"}]}),
        ].map(|actor| Actor::read(&actor));
        let closed = HashSet::from(["a".to_owned()]);
        assert_eq!(
            rows(&actors, "", &closed)
                .iter()
                .map(|r| r.index)
                .collect::<Vec<_>>(),
            [0, 3]
        );
        for query in [" spotLIGHT ", "lamp"] {
            assert_eq!(
                rows(&actors, query, &closed),
                [Row {
                    index: 2,
                    depth: 0,
                    branch: false
                }]
            );
        }
        let open = rows(&actors, "", &HashSet::new());
        assert_eq!(open[2].depth, 2);
        assert!(open[0].branch && open[1].branch);
        use super::{DropAt::*, destination};
        assert_eq!(destination(&actors, "a", 2, Inside), None);
        assert_eq!(
            destination(&actors, "c", 1, Before),
            Some(("a".into(), "b".into()))
        );
        assert_eq!(
            destination(&actors, "d", 1, Inside),
            Some(("b".into(), String::new()))
        );
        assert_eq!(
            destination(&actors, "d", 2, After),
            Some(("b".into(), String::new()))
        );
    }
}
