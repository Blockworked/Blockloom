//! A component's lists, folded under their titles over its form. An item
//! opens under its row at the panel's whole width, where a form nested in a
//! form has no room left for its values.

use super::super::{Inspector, Kit};
use super::{Detail, Spec};
use crate::{frame, workspace::tool_with_id};
use blockloom_core::corridor::kernel::{Attachment, Join, Knot, Lane, Strip, Surface};
use blockloom_core::worldgen::{self, Kept};
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::rc::Rc;

/// How a list gets another item.
pub(super) enum Add {
    /// This one goes last, given the component and the items there are.
    Last(fn(&Value, usize) -> Value),
    /// The actor's own command knows where the next one belongs.
    Command(&'static str),
}

pub(super) struct List {
    tag: &'static str,
    /// Where it is in the component.
    pub path: &'static str,
    title: &'static str,
    /// One item of it, for buttons and for items with no name.
    pub one: &'static str,
    pub spec: fn(&Value, &Value) -> Spec,
    pub add: Add,
}

fn surfaces(component: &Value) -> Vec<String> {
    component["corridor"]["profile"]["surfaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["name"].as_str().map(String::from))
        .collect()
}

fn first_surface(component: &Value) -> String {
    surfaces(component).into_iter().next().unwrap_or_default()
}

pub(super) const LISTS: &[List] = &[
    List {
        tag: "Corridor",
        path: "/corridor/path/knots",
        title: "Knots",
        one: "Knot",
        spec: |_, _| Spec::of::<Knot>("item"),
        add: Add::Command("add_knot"),
    },
    List {
        tag: "Corridor",
        path: "/corridor/profile/strips",
        title: "Cross-section",
        one: "Strip",
        spec: |component, item| {
            Spec::of::<Strip>("item").choose("surface", &surfaces(component), item)
        },
        add: Add::Last(|component, _| {
            json!(Strip {
                points: vec![[-0.5, 0.5], [0.5, 0.5]],
                surface: first_surface(component),
                ..Strip::default()
            })
        }),
    },
    List {
        tag: "Corridor",
        path: "/corridor/profile/surfaces",
        title: "Surfaces",
        one: "Surface",
        spec: |_, _| Spec::of::<Surface>("item"),
        add: Add::Last(|_, _| json!(Surface::default())),
    },
    List {
        tag: "Corridor",
        path: "/corridor/profile/lanes",
        title: "Lanes",
        one: "Lane",
        spec: |_, _| Spec::of::<Lane>("item"),
        add: Add::Last(|_, _| {
            json!(Lane {
                usage: "walk".into(),
                ..Lane::default()
            })
        }),
    },
    List {
        tag: "Corridor",
        path: "/corridor/attachments",
        title: "Set along it",
        one: "Attachment",
        spec: |component, item| {
            Spec::of::<Attachment>("item").choose("surface", &surfaces(component), item)
        },
        add: Add::Last(|component, _| {
            let mut item = json!(Attachment {
                every: 5.0,
                ..Attachment::default()
            });
            item["shape"]["surface"] = first_surface(component).into();
            item
        }),
    },
    List {
        tag: "Corridor",
        path: "/corridor/joins",
        title: "Joins",
        one: "Join",
        spec: |_, _| Spec::of::<Join>("item"),
        add: Add::Last(|_, _| json!(Join::default())),
    },
    List {
        tag: "Worldgen",
        path: "/worldgen/surfaces",
        title: "Surfaces",
        one: "Surface",
        spec: |_, _| Spec::of::<worldgen::Surface>("item"),
        add: Add::Last(|_, _| json!(worldgen::Surface::default())),
    },
    List {
        tag: "Worldgen",
        path: "/worldgen/kept",
        title: "Kept land",
        one: "Kept land",
        spec: |_, _| Spec::of::<Kept>("item"),
        add: Add::Last(|_, _| json!(Kept::default())),
    },
];

impl List {
    /// Whether a component has any use for it as it is set now.
    fn used(&self, component: &Value) -> bool {
        let solid = component["worldgen"]["form"] == "Solid";
        match self.path {
            "/worldgen/surfaces" => solid,
            "/worldgen/kept" => !solid,
            _ => true,
        }
    }
}

/// Takes the lists shown here out of a component's own form.
pub(super) fn leave_out(tag: &str, fields: &mut Vec<Value>) {
    for list in LISTS.iter().filter(|l| l.tag == tag) {
        let mut names = list.path.split('/').skip(2);
        let (Some(first), second) = (names.next(), names.next()) else {
            continue;
        };
        if let Some(second) = second {
            for field in fields.iter_mut().filter(|f| f["name"] == first) {
                if let Some(children) = field["fields"].as_array_mut() {
                    children.retain(|c| c["name"] != second);
                }
            }
        } else {
            fields.retain(|f| f["name"] != first);
        }
    }
    fields
        .retain(|f| f["type"] != "struct" || f["fields"].as_array().is_none_or(|c| !c.is_empty()));
}

pub(super) fn items<'a>(component: &'a Value, list: &List) -> &'a [Value] {
    component
        .pointer(list.path)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The component with `items` for its `list`. One saved without the list,
/// as an empty one is, gets it.
pub(super) fn with_items(component: &Value, list: &List, items: Vec<Value>) -> Value {
    let mut next = component.clone();
    let mut at = &mut next;
    for name in list.path.split('/').skip(1) {
        at = &mut at[name];
    }
    *at = items.into();
    next
}

pub(super) fn name(list: &List, item: &Value, i: usize) -> String {
    match item["name"].as_str().filter(|n| !n.is_empty()) {
        Some(name) => name.to_owned(),
        None => format!("{} {}", list.one, i + 1),
    }
}

/// The item open for editing.
pub(super) struct Open {
    pub list: usize,
    pub index: usize,
    schema: Spec,
    pub form: Entity<StitchPropertyForm>,
    _edited: Subscription,
}

impl Open {
    /// Shows what the component holds now. False when the item is gone.
    pub fn sync(&self, component: &Value, cx: &mut App) -> bool {
        let Some(item) = items(component, &LISTS[self.list]).get(self.index) else {
            return false;
        };
        let value = self.schema.display(&json!({ "item": item }));
        self.form.update(cx, |form, cx| {
            form.form.value = value;
            cx.notify();
        });
        true
    }
}

impl Inspector {
    fn open_item(&mut self, tag: &'static str, list: usize, index: usize, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.components else {
            return;
        };
        let component = &panel.parts[tag];
        let Some(item) = items(component, &LISTS[list]).get(index) else {
            return;
        };
        let schema = (LISTS[list].spec)(component, item);
        let fields = schema.form(&json!({ "item": item }));
        let width = (self.width - 24.).max(176.);
        let form = cx.new(|_| super::picker::form(&panel.picker, self.kit.clone(), fields, width));
        let edited = cx.subscribe(&form, move |this, form, event: &PropertyEvent, cx| {
            let PropertyEvent::Changed(value) = event;
            let Some(panel) = &this.components else {
                return;
            };
            let Some(open) = panel
                .expanded
                .get(tag)
                .and_then(|d| d.item.as_ref())
                .filter(|open| open.form == form)
            else {
                return;
            };
            let mut all = items(&panel.parts[tag], &LISTS[list]).to_vec();
            let Some(item) = all.get_mut(index) else {
                return;
            };
            *item = open.schema.record(&json!({ "item": item }), value.clone())["item"].take();
            this.set_items(tag, list, all, cx);
        });
        if let Some(detail) = panel.expanded.get_mut(tag) {
            detail.item = Some(Open {
                list,
                index,
                schema,
                form,
                _edited: edited,
            });
        }
        cx.notify();
    }

    fn set_items(
        &mut self,
        tag: &'static str,
        list: usize,
        all: Vec<Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.components else {
            return;
        };
        let after = with_items(&panel.parts[tag], &LISTS[list], all);
        self.put_component(tag, after, cx);
    }
}

/// Every list of `tag`, with the item that is open.
pub(super) fn view(
    kit: &Rc<Kit>,
    tag: &'static str,
    actor: &str,
    component: &Value,
    detail: &Detail,
    cx: &Context<Inspector>,
) -> Div {
    let mut body = div().flex().flex_col().gap_1();
    for (l, list) in LISTS
        .iter()
        .enumerate()
        .filter(|(_, l)| l.tag == tag && l.used(component))
    {
        let all = items(component, list);
        let unfolded = detail.list == Some(l);
        let hover = kit.c("hover");
        let head = div()
            .id(list.path)
            .role(Role::Button)
            .aria_label(format!("{}, {}", list.title, all.len()))
            .aria_expanded(unfolded)
            .tab_index(0)
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_1()
            .px_1()
            .py(px(4.))
            .rounded(px(4.))
            .hover(move |s| s.bg(hover))
            .cursor_pointer()
            .child(frame::icon(
                kit,
                if unfolded {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                13.,
                "textDim",
            ))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(list.title))
            .child(
                div()
                    .text_color(kit.c("textDim"))
                    .child(all.len().to_string()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(detail) = this
                    .components
                    .as_mut()
                    .and_then(|p| p.expanded.get_mut(tag))
                {
                    detail.item = None;
                    detail.list = (detail.list != Some(l)).then_some(l);
                    cx.notify();
                }
            }));
        let command = json!({ "actorId": actor });
        let add = tool_with_id(
            kit,
            SharedString::from(format!("add-{}", list.path)),
            "Add",
            "plus",
            false,
            false,
        )
        .aria_label(format!("Add {}", list.one.to_lowercase()))
        .on_click(cx.listener(move |this, _, _, cx| {
            let fresh = match LISTS[l].add {
                Add::Command(name) => {
                    cx.emit((name, command.clone()));
                    return;
                }
                Add::Last(fresh) => fresh,
            };
            let Some(panel) = &mut this.components else {
                return;
            };
            let component = &panel.parts[tag];
            let mut all = items(component, &LISTS[l]).to_vec();
            let index = all.len();
            all.push(fresh(component, index));
            if let Some(detail) = panel.expanded.get_mut(tag) {
                detail.list = Some(l);
            }
            this.set_items(tag, l, all, cx);
            this.open_item(tag, l, index, cx);
        }));
        body = body.child(div().flex().items_center().child(head).child(add));
        if !unfolded {
            continue;
        }
        for (i, item) in all.iter().enumerate() {
            let label = name(list, item, i);
            let open = detail
                .item
                .as_ref()
                .filter(|open| open.list == l && open.index == i);
            let hover = kit.c("hover");
            let row = div()
                .id(SharedString::from(format!("{}/{i}", list.path)))
                .role(Role::Button)
                .aria_label(label.clone())
                .aria_expanded(open.is_some())
                .tab_index(0)
                .flex_1()
                .min_w_0()
                .truncate()
                .px_2()
                .py(px(3.))
                .rounded(px(4.))
                .when(open.is_some(), |s| s.bg(kit.c("panelRaised")))
                .hover(move |s| s.bg(hover))
                .cursor_pointer()
                .child(label.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let detail = this
                        .components
                        .as_mut()
                        .and_then(|p| p.expanded.get_mut(tag));
                    if let Some(detail) = detail
                        && detail
                            .item
                            .take_if(|open| open.list == l && open.index == i)
                            .is_some()
                    {
                        cx.notify();
                    } else {
                        this.open_item(tag, l, i, cx);
                    }
                }));
            let remove = tool_with_id(
                kit,
                SharedString::from(format!("remove-{}/{i}", list.path)),
                "Remove",
                "x",
                false,
                false,
            )
            .aria_label(format!("Remove {label}"))
            .on_click(cx.listener(move |this, _, _, cx| {
                let Some(panel) = &mut this.components else {
                    return;
                };
                let mut all = items(&panel.parts[tag], &LISTS[l]).to_vec();
                if i < all.len() {
                    all.remove(i);
                }
                if let Some(detail) = panel.expanded.get_mut(tag) {
                    detail.item = None;
                }
                this.set_items(tag, l, all, cx);
            }));
            body = body
                .child(div().pl_2().flex().items_center().child(row).child(remove))
                .children(open.map(|open| open.form.clone()));
        }
    }
    body
}
