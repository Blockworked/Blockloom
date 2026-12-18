//! Actor components without a dedicated editor use their native registry fields.
mod model;
use super::{Inspector, appearance::selected};
use crate::{frame, plugins::picker, workspace::tool};
use blockloom_app::Backend;
use blockloom_core::components::ActorComponent;
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use gpui::{prelude::*, *};
use model::{GROUPS, Spec, available, checked, merge, title};
use serde_json::{Value, json};

pub(super) struct Panel {
    pub open: bool,
    scope: Value,
    parts: Value,
    active: Option<Detail>,
    pending: Option<&'static str>,
    picker: Entity<picker::Picker>,
}

struct Detail {
    tag: &'static str,
    schema: Spec,
    form: Entity<StitchPropertyForm>,
    _edited: Subscription,
}

impl Inspector {
    pub(crate) fn edit_component(backend: &Backend, args: Value) -> Result<(), String> {
        let state = backend.dispatch("get_state", json!({}))?;
        let (scope, parts) = selected(&state)
            .filter(|(s, _)| *s == args["scope"])
            .ok_or("The selection changed: stop playback and select the actor again")?;
        let tag = args["tag"].as_str().unwrap_or_default();
        let three = state["project"]["world"]["mode"] == "ThreeD";
        if !available(tag, three) {
            return Err("Component unavailable: choose one for this scene".into());
        }
        let current = parts.iter().find(|c| c["component"] == tag);
        let actor = &scope["actorId"];
        if args["action"] == "add" {
            if current.is_none() {
                backend.dispatch("add_component", json!({"actorId":actor,"type":tag}))?;
            }
            return Ok(());
        }
        let current = current.ok_or("Component removed: add it again before editing")?;
        let old: ActorComponent =
            serde_json::from_value(current.clone()).map_err(|e| e.to_string())?;
        if args["action"] == "remove" {
            backend.dispatch(
                "remove_actor_component",
                json!({"actorId":actor,"name":old.name()}),
            )?;
            return Ok(());
        }
        let mut record = current.clone();
        merge(&mut record, &args["before"], &args["after"])?;
        if record["component"] != tag {
            return Err("Invalid edit: keep the component type".into());
        }
        let next = checked(record)?;
        if next != old {
            backend.dispatch(
                "set_actor_component",
                json!({"actorId":actor,"name":old.name(),
                "component":next,"separateUndo":true}),
            )?;
        }
        Ok(())
    }

    pub(super) fn sync_components(&mut self, state: &Value, cx: &mut Context<Self>) {
        let Some((scope, parts)) = selected(state) else {
            if self.components.take().is_some() {
                cx.notify();
            }
            return;
        };
        if self.components.as_ref().is_none_or(|p| p.scope != scope) {
            self.components = Some(Panel {
                scope,
                parts: json!({}),
                open: false,
                active: None,
                pending: None,
                picker: cx.new(|_| picker::Picker::inspector(self.kit.clone(), state)),
            });
            cx.notify();
        }
        let panel = self.components.as_mut().unwrap();
        let mut count = 0;
        let mut changed = false;
        for part in parts {
            let Some(name) = part["component"]
                .as_str()
                .filter(|t| available(t, self.three_d))
            else {
                continue;
            };
            count += 1;
            if panel.parts[name] != *part {
                panel.parts[name] = part.clone();
                changed = true;
            }
        }
        if panel.parts.as_object().unwrap().len() != count {
            panel
                .parts
                .as_object_mut()
                .unwrap()
                .retain(|k, _| parts.iter().any(|c| c["component"] == *k));
            changed = true;
        }
        if !changed {
            return;
        }
        if let Some(tag) = panel.pending.filter(|tag| !panel.parts[*tag].is_null()) {
            self.open_component(tag, cx);
            return;
        }
        if let Some(detail) = &panel.active {
            let current = &panel.parts[detail.tag];
            if current.is_null() {
                panel.active = None;
            } else {
                let value = detail.schema.display(current);
                detail.form.update(cx, |form, cx| {
                    if form.form.value != value {
                        form.form.value = value;
                        cx.notify();
                    }
                });
            }
        }
        cx.notify();
    }

    fn open_component(&mut self, tag: &'static str, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.components else {
            return;
        };
        panel.pending = None;
        let current = &panel.parts[tag];
        let schema = Spec::new(tag, self.three_d);
        let fields = schema.form(current);
        let form =
            cx.new(|_| picker::form(&panel.picker, self.kit.clone(), fields, Self::WIDTH - 24.));
        let edited = cx.subscribe(&form, |this, form, event: &PropertyEvent, cx| {
            let Some(p) = &mut this.components else {
                return;
            };
            let Some(detail) = p.active.as_ref().filter(|d| d.form == form) else {
                return;
            };
            let PropertyEvent::Changed(value) = event;
            let before = &p.parts[detail.tag];
            let after = detail.schema.record(before, value.clone());
            if after == *before {
                return;
            }
            let args = json!({
                "scope": p.scope, "action": "edit", "tag": detail.tag,
                "before": before, "after": after
            });
            // Always display canonical values, including after a rejected edit.
            if let Ok(next) = checked(after) {
                p.parts[detail.tag] = json!(next);
            }
            form.update(cx, |f, cx| {
                f.form.value = detail.schema.display(&p.parts[detail.tag]);
                cx.notify();
            });
            cx.emit(("_gpui_component", args));
        });
        panel.active = Some(Detail {
            tag,
            schema,
            form,
            _edited: edited,
        });
        cx.notify();
    }

    pub(super) fn component_header(&self, header: Stateful<Div>, cx: &Context<Self>) -> Div {
        let row = div()
            .flex()
            .items_center()
            .flex_none()
            .gap_1()
            .child(header.flex_1().min_w_0());
        let Some(p) = &self.components else {
            return row;
        };
        let active = p.open && self.expanded;
        row.child(
            frame::button(&self.kit, if active { "Done" } else { "Components" }, false)
                .text_size(px(12.))
                .h(px(26.))
                .px_1()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(p) = &mut this.components {
                        this.expanded = true;
                        p.open = !active;
                        p.pending = None;
                        p.active = None;
                        cx.notify();
                    }
                })),
        )
    }
}

impl Panel {
    pub(super) fn view(
        &self,
        panel: Div,
        inspector: &Inspector,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Div {
        let kit = &inspector.kit;
        let mut list = div()
            .id("actor-components")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_1()
            .list_scroll_y(window, cx)
            .text_size(px(12.));
        if let Some(detail) = &self.active {
            let tag = detail.tag;
            let args = json!({"scope":self.scope,"tag":tag,"action":"remove"});
            let bar = div()
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .child(
                    tool(kit, "All components", "chevron-left", false, false).on_click(
                        cx.listener(|this, _, _, cx| {
                            if let Some(p) = &mut this.components {
                                p.active = None;
                                cx.notify();
                            }
                        }),
                    ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title(tag)),
                )
                .child(
                    tool(kit, "Remove component", "trash-2", false, false).on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(("_gpui_component", args.clone()))),
                    ),
                );
            let mut content = div()
                .id(tag)
                .flex_1()
                .min_h_0()
                .list_scroll_y(window, cx)
                .text_size(px(12.))
                .child(detail.form.clone());
            if tag == "Persist" {
                content = content.child("Keep this actor and its state across scenes.");
            }
            return panel.child(bar).child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_1()
                    .child(content)
                    .child(self.picker.clone()),
            );
        }
        for &(group, items) in GROUPS {
            list = list.child(
                div()
                    .flex_none()
                    .py_1()
                    .text_color(kit.c("textDim"))
                    .child(group),
            );
            for &(tag, label) in items {
                if !available(tag, inspector.three_d) {
                    continue;
                }
                let held = !self.parts[tag].is_null();
                let args = json!({"scope":self.scope,"tag":tag,"action":"add"});
                let hover = kit.c("hover");
                list = list.child(
                    div()
                        .id(tag)
                        .role(Role::Button)
                        .aria_label(format!("{} {label}", if held { "Edit" } else { "Add" }))
                        .tab_index(0)
                        .cursor_pointer()
                        .flex_none()
                        .flex()
                        .items_center()
                        .px_2()
                        .h(px(29.))
                        .rounded(px(4.))
                        .when(held, |r| r.bg(kit.c("panelRaised")))
                        .hover(move |s| s.bg(hover))
                        .child(div().flex_1().child(label))
                        .child(frame::icon(
                            kit,
                            if held { "chevron-right" } else { "plus" },
                            15.,
                            if held { "accent" } else { "textDim" },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if held {
                                this.open_component(tag, cx);
                            } else if let Some(panel) = &mut this.components {
                                panel.pending = Some(tag);
                                cx.emit(("_gpui_component", args.clone()));
                            }
                        })),
                );
            }
        }
        panel.child(list)
    }
}

#[cfg(test)]
mod tests;
