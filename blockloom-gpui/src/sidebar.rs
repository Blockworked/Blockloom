//! The actor tree has its own search and scrolling state, separate from the canvas.
pub(crate) mod inspector;

use crate::backend::Command;
#[cfg(not(target_arch = "wasm32"))]
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::{
    color,
    controls::{ControlEvent, Kit, StitchControl},
    paint_list,
    popups::{MenuEvent, StitchMenu},
};
use blockstitch_view::{
    controls::{Combo, Control, Field},
    popups::MenuItem,
    scene::Item,
};
use gpui::{prelude::*, *};
pub use inspector::Inspector;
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
    visible: Option<bool>,
    prefab: bool,
    asset: Option<(String, &'static str)>,
    swatch: Hsla,
    round: bool,
}

impl Actor {
    fn read(a: &Value) -> Self {
        let name = a["name"].as_str().unwrap_or_default().to_owned();
        let mut terms = name.to_lowercase();
        let mut parent = None;
        let mut visible = None;
        let mut prefab = false;
        let mut visual = &Value::Null;
        for c in a["components"].as_array().into_iter().flatten() {
            if let Some(kind) = c["component"].as_str() {
                terms.push('\n');
                terms.push_str(&kind.to_lowercase());
                match kind {
                    "Parent" => parent = c["parent"].as_str().map(str::to_owned),
                    "Render" => visible = c["visible"].as_bool(),
                    "Prefab" => {
                        prefab = true;
                        if let Some(path) = c["prefab"]["source"]["path"].as_str() {
                            terms.push('\n');
                            terms.push_str(&path.to_lowercase());
                        }
                    }
                    "Look" => visual = &c["visual"],
                    _ => {}
                }
            }
        }
        let shape = visual["shape"].as_str().unwrap_or_default();
        terms.push('\n');
        terms.push_str(&shape.to_lowercase());
        let asset = visual["path"].as_str().and_then(|path| {
            let icon = match shape {
                "Image" => "image",
                "Model" => "box",
                _ => return None,
            };
            if path.trim().is_empty() {
                return None;
            }
            terms.push('\n');
            terms.push_str(&path.to_lowercase());
            Some((path.to_owned(), icon))
        });
        Self {
            id: a["id"].as_str().unwrap_or_default().to_owned(),
            name,
            terms,
            parent,
            visible,
            prefab,
            asset,
            swatch: color(visual["color"].as_str().unwrap_or("#8e8e93"), 1.),
            round: matches!(shape, "Circle" | "Sphere"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Rename,
    Duplicate,
    ShowAsset,
    Visible(bool),
    TopLevel,
    SavePrefab,
    Delete,
}

impl Action {
    fn available(self, running: bool, scene: bool) -> bool {
        match self {
            Self::ShowAsset | Self::SavePrefab => !running && !scene,
            _ => !(running && scene),
        }
    }

    fn menu(actor: &Actor) -> Vec<(Option<Self>, MenuItem)> {
        let mut entries = Vec::new();
        let mut add = |action, title: &str, icon: &str| {
            entries.push((
                Some(action),
                MenuItem {
                    text: title.into(),
                    icon_name: icon.into(),
                    enabled: true,
                    danger: action == Self::Delete,
                    ..Default::default()
                },
            ));
        };
        add(Self::Rename, "Rename", "pencil");
        add(Self::Duplicate, "Duplicate", "copy");
        if actor.asset.is_some() {
            add(Self::ShowAsset, "Show in Assets", "folder-open");
        }
        if let Some(visible) = actor.visible {
            add(
                Self::Visible(!visible),
                if visible { "Hide actor" } else { "Show actor" },
                "eye",
            );
        }
        if actor.parent.is_some() {
            add(Self::TopLevel, "Move to top level", "arrow-left");
        }
        if !cfg!(target_arch = "wasm32") && !actor.prefab {
            add(Self::SavePrefab, "Save as prefab", "package");
        }
        add(Self::Delete, "Delete", "trash-2");
        entries.insert(entries.len() - 1, (None, MenuItem::separator()));
        entries
    }

    fn command(self, actors: &[Actor], id: &str) -> Option<Command> {
        // Resolve by id again: rows can change while the menu is open.
        let actor = actors.iter().find(|a| a.id == id)?;
        Some(match self {
            Self::Rename => ("rename_actor", json!({"actorId":id,"name":actor.name})),
            Self::Duplicate => ("duplicate_actor", json!({"actorId":id})),
            Self::ShowAsset => ("_gpui_show_asset", json!({"path":actor.asset.as_ref()?.0})),
            Self::Visible(on) if actor.visible == Some(!on) => (
                "set_property",
                json!({
                    "target":format!("actor:{id}/Render"), "path":"visible", "value":on
                }),
            ),
            Self::TopLevel if actor.parent.is_some() => {
                ("move_actor", json!({"actorId":id,"parent":"","before":""}))
            }
            Self::SavePrefab if !actor.prefab => ("create_prefab", json!({"actorId":id})),
            Self::Delete => ("remove_actor", json!({"actorId":id,"name":actor.name})),
            _ => return None,
        })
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

pub(crate) fn checkpoint_scene(state: &Value) -> bool {
    // Inspector edits compare the projected panel with the worker's full project.
    let project = &state["project"];
    project["checkpoint"]["scenario"] == "Scene"
        || project["systems"]["checkpoint"]["scenario"] == "Scene"
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn fixed_room(state: &Value) -> bool {
    !state["project"]["checkpoint"].is_null() && !checkpoint_scene(state)
}

pub(crate) fn shapes(three_d: bool, scene: bool) -> &'static [(&'static str, &'static str)] {
    if scene {
        return &[("Square", "Rect"), ("Ball", "Circle")];
    }
    if three_d {
        &[
            ("Box", "Cuboid"),
            ("Sphere", "Sphere"),
            ("Capsule", "Capsule"),
            ("Ground plane", "Plane"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Model", "Model"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Tilemap", "Tilemap"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Road", "corridor:Road"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Path", "corridor:Path"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Rails", "corridor:Rails"),
            #[cfg(not(target_arch = "wasm32"))]
            ("River", "corridor:River"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Pipe", "corridor:Pipe"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Generated land", "land:Terrain"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Generated crags", "land:Solid"),
        ]
    } else {
        &[
            ("Square", "Rect"),
            ("Ball", "Circle"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Image", "Image"),
            #[cfg(not(target_arch = "wasm32"))]
            ("Tilemap", "Tilemap"),
        ]
    }
}

/// What adds the actor one of [`shapes`] stands for.
pub(crate) fn add_shape(shape: &str) -> (&'static str, serde_json::Value) {
    match shape.split_once(':') {
        Some(("corridor", preset)) => ("create_corridor", json!({"preset": preset})),
        Some(("land", form)) => ("add_land", json!({"form": form})),
        _ => ("add_actor", json!({"shape": shape})),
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

/// A `.blockui` screen the scene draws.
#[derive(Debug, Clone, PartialEq)]
struct Screen {
    path: String,
    place: &'static str,
}

impl Screen {
    fn list(state: &Value) -> Vec<Self> {
        let project = &state["project"];
        [
            &project["world"]["screens"],
            &project["settings"]["screens"],
        ]
        .into_iter()
        .filter_map(Value::as_array)
        .flatten()
        .filter_map(|layer| {
            Some(Self {
                path: layer["screen"].as_str()?.to_owned(),
                place: match layer["space"]["on"].as_str() {
                    Some("World") => "In the world",
                    Some("Actor") => "On an actor",
                    Some("Head") => "On the head",
                    Some("LeftHand") => "Left hand",
                    Some("RightHand") => "Right hand",
                    _ => "Flat",
                },
            })
        })
        .collect()
    }
}

pub struct Actors {
    kit: Rc<Kit>,
    actors: Vec<Actor>,
    collapsed: HashSet<String>,
    visible: Vec<Row>,
    selected: Option<String>,
    selected_row: Option<usize>,
    /// The screens this scene draws, and where each is.
    screens: Vec<Screen>,
    selected_screen: Option<String>,
    query: String,
    search: Entity<StitchControl>,
    add: Entity<StitchControl>,
    scroll: UniformListScrollHandle,
    pub three_d: bool,
    checkpoint_scene: bool,
    #[cfg(target_arch = "wasm32")]
    pub inspector: Entity<Inspector>,
    menu: Option<Entity<StitchMenu>>,
    running: bool,
}

impl EventEmitter<Command> for Actors {}

impl Actors {
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    pub fn editing(&self, window: &Window, cx: &App) -> bool {
        self.search.focus_handle(cx).is_focused(window)
    }

    pub fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        let size = Some(((width - 16.).max(120.), 28.));
        if self.search.read(cx).size != size {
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
                model: shapes(three_d, false)
                    .iter()
                    .map(|(label, _)| label.to_string())
                    .collect(),
                current_index: usize::MAX,
                enabled: true,
                placeholder_text: "Add actor".into(),
                ..Default::default()
            };
            let mut add = StitchControl::new(Control::Combo(combo), kit.clone(), window, cx);
            add.size = Some((100., 28.));
            add.set_accessible_name(Some("Add actor".into()), cx);
            add
        });
        cx.subscribe(&add, |this, add, event: &ControlEvent, cx| {
            if let ControlEvent::Selected(index) = event
                && !(this.checkpoint_scene && this.running)
                && let Some((_, shape)) = shapes(this.three_d, this.checkpoint_scene).get(*index)
            {
                add.update(cx, |add, cx| {
                    if let Control::Combo(combo) = &mut add.control {
                        combo.current_index = usize::MAX;
                    }
                    cx.notify();
                });
                this.clear_search(cx);
                cx.emit(add_shape(shape));
            }
        })
        .detach();
        #[cfg(target_arch = "wasm32")]
        let inspector = {
            let inspector = cx.new(|cx| Inspector::new(&kit, three_d, window, cx));
            cx.subscribe(&inspector, |_, _, command: &Command, cx| {
                cx.emit(command.clone())
            })
            .detach();
            inspector
        };
        Self {
            #[cfg(target_arch = "wasm32")]
            inspector,
            kit,
            actors: vec![],
            collapsed: HashSet::new(),
            visible: vec![],
            selected: None,
            selected_row: None,
            screens: Vec::new(),
            selected_screen: None,
            query: String::new(),
            search,
            add,
            scroll: UniformListScrollHandle::new(),
            three_d,
            checkpoint_scene: false,
            menu: None,
            running: false,
        }
    }
    pub(crate) fn clear_search(&mut self, cx: &mut Context<Self>) {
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
        let running = state["running"] == true || state["paused"] == true;
        let playback_changed = self.running != running;
        self.running = running;
        let scene = checkpoint_scene(state);
        if scene != self.checkpoint_scene || (scene && playback_changed) {
            self.checkpoint_scene = scene;
            self.menu = None;
            self.add.update(cx, |add, cx| {
                if let Control::Combo(combo) = &mut add.control {
                    combo.model = shapes(self.three_d, scene)
                        .iter()
                        .map(|(name, _)| name.to_string())
                        .collect();
                    combo.enabled = !scene || !running;
                    combo.current_index = usize::MAX;
                }
                cx.notify();
            });
            cx.notify();
        }
        let screens = Screen::list(state);
        let screen = state["selected_screen"].as_str();
        if self.screens != screens || self.selected_screen.as_deref() != screen {
            self.screens = screens;
            self.selected_screen = screen.map(str::to_owned);
            cx.notify();
        }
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
        } else if selection_changed || playback_changed {
            self.find_selection();
        } else {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        self.inspector
            .update(cx, |inspector, cx| inspector.sync(state, cx));
        if selection_changed && let Some(i) = self.selected_row {
            self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    fn activate(&mut self, id: &str, action: Action, cx: &mut Context<Self>) {
        if !action.available(self.running, self.checkpoint_scene) {
            return;
        }
        let Some(command) = action.command(&self.actors, id) else {
            return;
        };
        if action == Action::Duplicate {
            self.clear_search(cx);
        }
        cx.emit(command);
    }

    fn open_menu(
        &mut self,
        id: &str,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.running && self.checkpoint_scene {
            return;
        }
        let Some(actor) = self.actors.iter().find(|a| a.id == id) else {
            return;
        };
        let (actions, items): (Vec<_>, _) = Action::menu(actor)
            .into_iter()
            .filter(|(action, _)| {
                action.is_none_or(|action| action.available(self.running, self.checkpoint_scene))
            })
            .unzip();
        let previous = window.focused(cx);
        let menu = cx.new(|cx| {
            let mut menu = StitchMenu::new(self.kit.clone(), items, at, window, cx);
            menu.accessible_name = Some(format!("Actions for {}", actor.name));
            menu
        });
        let id = id.to_owned();
        cx.subscribe_in(
            &menu,
            window,
            move |this, source, event: &MenuEvent, window, cx| {
                if this.menu.as_ref() != Some(source) {
                    return;
                }
                this.menu = None;
                if source.focus_handle(cx).is_focused(window)
                    && let Some(focus) = &previous
                {
                    focus.focus(window, cx);
                }
                if let MenuEvent::Triggered(index) = event
                    && let Some(Some(action)) = actions.get(*index)
                {
                    this.activate(&id, *action, cx);
                }
                cx.notify();
            },
        )
        .detach();
        self.menu = Some(menu);
        cx.notify();
    }

    fn row(&self, idx: usize, cx: &Context<Self>) -> Stateful<Div> {
        let row = &self.visible[idx];
        let actor = &self.actors[row.index];
        let id = actor.id.clone();
        let selected = self.selected_row == Some(idx);
        let editable = !(self.running && self.checkpoint_scene);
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
        let menu_id = id.clone();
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
            .when(editable, |row| {
                row.on_drag(
                    DraggedActor {
                        id: id.clone(),
                        name: actor.name.clone(),
                        kit: kit.clone(),
                    },
                    |drag, _, _, cx| cx.new(|_| drag.clone()),
                )
            })
            .w_full()
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .pl(px(4. + row.depth.min(6) as f32 * 16.))
            .pr_2()
            .cursor_pointer()
            .when(selected, |r| {
                r.bg(kit.c("hover")).font_weight(FontWeight::SEMIBOLD)
            })
            .when(!selected, |r| r.hover(move |s| s.bg(hover)))
            .child(branch)
            .child(if let Some((_, glyph)) = &actor.asset {
                icon(kit, glyph).into_any_element()
            } else {
                div()
                    .size(px(14.))
                    .flex_none()
                    .rounded(px(if actor.round { 7. } else { 3. }))
                    .bg(actor.swatch)
                    .border_1()
                    .border_color(kit.c("border"))
                    .into_any_element()
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(actor.visible == Some(false), |name| {
                        name.text_color(kit.c("textDim"))
                    })
                    .child(actor.name.clone()),
            )
            .when(selected && editable, |row| {
                let target = menu_id.clone();
                row.child(
                    div()
                        .id("actor-actions")
                        .role(Role::Button)
                        .aria_label("Actor actions")
                        .tab_index(0)
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(24.))
                        .rounded(px(4.))
                        .hover(move |s| s.bg(hover))
                        .child(icon(kit, "ellipsis"))
                        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            this.open_menu(&target, e.position(), window, cx);
                        })),
                )
            })
            .when(actor.prefab, |row| row.child(icon(kit, "package")))
            .when(cx.has_active_drag(), |row| {
                if cfg!(target_arch = "wasm32") || self.checkpoint_scene {
                    let above = zone(DropAt::Before, 0., 16.);
                    let below = zone(DropAt::After, 16., 16.);
                    return row.child(above).child(below);
                }
                row.child(zone(DropAt::Before, 0., 8.))
                    .child(zone(DropAt::Inside, 8., 16.))
                    .child(zone(DropAt::After, 24., 8.))
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_menu(&menu_id, event.position, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                if e.click_count() == 2 && this.selected.as_ref() == Some(&id) {
                    this.activate(&id, Action::ShowAsset, cx);
                } else {
                    cx.emit(("select_actor", json!({"actorId":id})));
                }
            }))
    }
}

impl Render for Actors {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let title = div()
            .id("actors-heading")
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .child(match self.actors.len() {
                1 => "1 actor".to_owned(),
                n => format!("{n} actors"),
            });
        #[cfg(not(target_arch = "wasm32"))]
        let title =
            crate::workspace::handle(title, crate::workspace::PanelId::Actors, "Actors", kit);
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl_2()
                    .child(title)
                    .child(self.add.clone()),
            )
            .child(self.search.clone());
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
                        blockstitch_gpui::list_scroll::vertical_list(
                            uniform_list(
                                "actors",
                                self.visible.len(),
                                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                    range.map(|idx| this.row(idx, cx)).collect()
                                }),
                            ),
                            &self.scroll,
                            window,
                            cx,
                        )
                        .size_full(),
                    ),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !self.screens.is_empty() {
            panel = panel.child(self.screen_list(window, cx));
        }
        panel.children(self.menu.clone())
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Actors {
    /// The scene's screens under its actors: picking one places it.
    fn screen_list(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let hover = kit.c("hover");
        let mut list = div()
            .id("scene-screens")
            .flex()
            .flex_none()
            .flex_col()
            .max_h(px(168.))
            .list_scroll_y(window, cx);
        for (i, screen) in self.screens.iter().enumerate() {
            let selected = self.selected_screen.as_deref() == Some(screen.path.as_str());
            let path = screen.path.clone();
            let name = inspector::screen::name(&screen.path).to_owned();
            list = list.child(
                div()
                    .id(("screen", i))
                    .role(Role::Button)
                    .aria_label(format!("Screen {name}, {}", screen.place))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .h(px(28.))
                    .px_2()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .when(selected, |row| {
                        row.bg(kit.c("hover")).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!selected, |row| row.hover(move |s| s.bg(hover)))
                    .child(icon(kit, "app-window"))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(kit.c("textDim"))
                            .child(screen.place),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(("select_screen", json!({"path": path})));
                    })),
            );
        }
        div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .pl_2()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Screens"),
            )
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Actor, HashSet, Row, json, rows};

    #[test]
    fn an_actor_finds_its_current_art_by_shape_or_filename() {
        let actor = |shape: &str, path: &str| {
            Actor::read(&json!({
                "id":"actor","name":"Player","components":[
                    {"component":"Look","visual":{"shape":shape,"path":path}}
                ]
            }))
        };
        let mut actors = [actor("Image", "assets/Frog.png")];
        for query in ["frog.png", "image"] {
            assert_eq!(rows(&actors, query, &HashSet::new()).len(), 1);
        }
        assert!(
            Action::menu(&actors[0])
                .iter()
                .any(|(a, _)| *a == Some(Action::ShowAsset))
        );
        actors[0] = actor("Model", "Rocket.glb");
        assert_eq!(
            Action::ShowAsset.command(&actors, "actor").unwrap().1["path"],
            "Rocket.glb"
        );
        actors[0] = actor("Model", "");
        assert!(Action::ShowAsset.command(&actors, "actor").is_none());
    }

    #[test]
    fn actor_menu_tracks_the_clicked_actor_across_filtering_and_reordering() {
        use Action::*;
        let mut actors = [
            json!({"id":"parent","name":"Parent","components":[{"component":"Prefab"}]}),
            json!({"id":"child","name":"Bird","components":[
                {"component":"Parent","parent":"parent"},{"component":"Render","visible":true}
            ]}),
        ]
        .map(|actor| Actor::read(&actor));
        let row = &rows(&actors, "bird", &HashSet::new())[0];
        let target = &actors[row.index];
        let id = target.id.clone();
        let actions = |actor: &Actor| {
            Action::menu(actor)
                .into_iter()
                .filter_map(|(action, item)| {
                    assert_eq!(item.selectable(), action.is_some());
                    assert_eq!(item.danger, action == Some(Delete));
                    action
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            actions(target),
            [
                Rename,
                Duplicate,
                Visible(false),
                TopLevel,
                SavePrefab,
                Delete
            ]
        );
        assert_eq!(actions(&actors[0]), [Rename, Duplicate, Delete]);
        actors.swap(0, 1);
        actors[0].name = "Finch".into();
        assert_eq!(
            Rename.command(&actors, &id).unwrap(),
            ("rename_actor", json!({"actorId":"child","name":"Finch"}))
        );
        assert_eq!(
            Delete.command(&actors, &id).unwrap(),
            ("remove_actor", json!({"actorId":"child","name":"Finch"}))
        );
        assert_eq!(
            Duplicate.command(&actors, &id).unwrap(),
            ("duplicate_actor", json!({"actorId":"child"}))
        );
        assert_eq!(
            TopLevel.command(&actors, &id).unwrap(),
            (
                "move_actor",
                json!({"actorId":"child","parent":"","before":""})
            )
        );
        assert_eq!(
            SavePrefab.command(&actors, &id).unwrap(),
            ("create_prefab", json!({"actorId":"child"}))
        );
        assert_eq!(
            Visible(false).command(&actors, &id).unwrap(),
            (
                "set_property",
                json!({"target":"actor:child/Render","path":"visible","value":false})
            )
        );
        actors[0].prefab = true;
        actors[0].visible = Some(false);
        actors[0].parent = None;
        assert_eq!(
            actions(&actors[0]),
            [Rename, Duplicate, Visible(true), Delete]
        );
        for action in [Visible(false), TopLevel, SavePrefab] {
            assert!(action.command(&actors, &id).is_none());
        }
        for action in actions(&actors[0]) {
            assert!(action.command(&actors[1..], &id).is_none());
        }
    }

    #[test]
    fn prefab_file_search_finds_renamed_members_under_closed_parents() {
        let actors = [
            json!({"id":"car","name":"Vehicle"}),
            json!({"id":"part","name":"Wheel","components":[
                {"component":"Parent","parent":"car"},
                {"component":"Prefab","prefab":{"source":{"path":"assets/prefabs/Truck.blockprefab"}}}
            ]}),
        ].map(|actor| Actor::read(&actor));
        let matches = rows(&actors, "TRUCK", &HashSet::from(["car".into()]));
        assert_eq!(matches.len(), 1);
        assert_eq!(actors[matches[0].index].id, "part");
    }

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
