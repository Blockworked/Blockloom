//! Actor components without a dedicated editor use their native registry fields.
pub(super) mod model;
use super::{Control, ControlEvent, Field, Inspector, StitchControl, appearance::selected};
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
    search: Option<Entity<StitchControl>>,
    query: String,
    scope: Value,
    parts: Value,
    encounter_trace: Value,
    workbench_rehearsal: Value,
    active: Option<Detail>,
    pending: Option<&'static str>,
    picker: Entity<picker::Picker>,
}

impl Panel {
    pub(super) fn set_width(&self, width: f64, cx: &mut Context<Inspector>) {
        if let Some(search) = &self.search {
            search.update(cx, |field, cx| {
                field.size = Some((width, 28.));
                cx.notify();
            });
        }
        if let Some(detail) = &self.active {
            detail.form.update(cx, |f, cx| {
                f.width = width;
                cx.notify();
            });
        }
    }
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
                encounter_trace: Value::Null,
                workbench_rehearsal: Value::Null,
                open: false,
                search: None,
                query: String::new(),
                active: None,
                pending: None,
                picker: cx.new(|_| picker::Picker::inspector(self.kit.clone(), state)),
            });
            cx.notify();
        }
        let panel = self.components.as_mut().unwrap();
        let mut count = 0;
        let mut changed = false;
        let next_trace = state["status"]["encounter_trace"].clone();
        if panel.encounter_trace != next_trace {
            panel.encounter_trace = next_trace;
            changed = true;
        }
        let next_rehearsal = state["workbench_rehearsal"].clone();
        if panel.workbench_rehearsal != next_rehearsal {
            panel.workbench_rehearsal = next_rehearsal;
            changed = true;
        }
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
        let form_width = (self.width - 24.).max(176.);
        let form = cx.new(|_| picker::form(&panel.picker, self.kit.clone(), fields, form_width));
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
        let row = div().flex_none().flex().flex_col().gap_1().child(header);
        let Some(panel) = &self.components else {
            return row;
        };
        if !self.expanded {
            return row;
        }
        let active = panel.open;
        let kit = &self.kit;
        let hover = kit.c("hover");
        let label = if active { "Done" } else { "Add component" };
        row.child(
            div()
                .id("component-toggle")
                .role(Role::Button)
                .aria_label(label)
                .tab_index(0)
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .cursor_pointer()
                .h(px(30.))
                .rounded(px(5.))
                .border_1()
                .border_color(kit.c("border"))
                .bg(kit.c("panelRaised"))
                .hover(move |s| s.bg(hover))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(frame::icon(
                    kit,
                    if active { "check" } else { "plus" },
                    14.,
                    "textDim",
                ))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let Some(panel) = &mut this.components else {
                        return;
                    };
                    panel.open = !active;
                    panel.pending = None;
                    panel.active = None;
                    panel.search = None;
                    panel.query.clear();
                    if !active {
                        let search = cx.new(|cx| {
                            let mut field = StitchControl::new(
                                Control::Field(Field {
                                    placeholder_text: "Find a component".into(),
                                    enabled: true,
                                    font_size: Some(12.),
                                    ..Default::default()
                                }),
                                this.kit.clone(),
                                window,
                                cx,
                            );
                            field.size = Some(((this.width - 24.).max(176.), 28.));
                            field.set_accessible_name(Some("Find a component".into()), cx);
                            field
                        });
                        cx.subscribe(&search, |this, source, event: &ControlEvent, cx| {
                            if let ControlEvent::Edited(text) = event
                                && let Some(p) = &mut this.components
                                && p.search.as_ref() == Some(&source)
                            {
                                p.query = text.trim().to_lowercase();
                                cx.notify();
                            }
                        })
                        .detach();
                        search.focus_handle(cx).focus(window, cx);
                        panel.search = Some(search);
                    } else {
                        this.focus.focus(window, cx);
                    }
                    cx.notify();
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
            if tag == "EncounterZone" {
                let actor_id = self.scope["actorId"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let zone_id = self.parts[tag]["zone_id"].as_str().unwrap_or_default();
                let hover = kit.c("hover");
                let dim = kit.c("textDim");
                let rehearse_args = json!({"actorId": actor_id});
                let mut trace_box = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .mt_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(kit.c("borderSoft"))
                    .text_size(px(11.))
                    .text_color(dim)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .text_color(kit.c("text"))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Encounter trace"),
                            )
                            .child(
                                div()
                                    .id("encounter-rehearse")
                                    .role(Role::Button)
                                    .aria_label("Rehearse encounter zone")
                                    .tab_index(0)
                                    .px_2()
                                    .py(px(3.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(kit.c("border"))
                                    .bg(kit.c("panelRaised"))
                                    .hover(move |s| s.bg(hover))
                                    .cursor_pointer()
                                    .text_color(kit.c("text"))
                                    .child("Rehearse")
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(("rehearse_encounter", rehearse_args.clone()));
                                    })),
                            ),
                    );
                let mut shown_rows = 0usize;
                for (prefix, source) in [
                    ("Rehearsal", &self.workbench_rehearsal),
                    ("Live", &self.encounter_trace),
                ] {
                    if let Some(rows) = source.as_array() {
                        for row in rows.iter().rev() {
                            let row_actor = row["zone_actor"].as_str().unwrap_or_default();
                            let row_zone = row["zone_id"].as_str().unwrap_or_default();
                            if !actor_id.is_empty()
                                && row_actor != actor_id
                                && (zone_id.is_empty() || row_zone != zone_id)
                            {
                                continue;
                            }
                            let reason = row["reason"].as_str().unwrap_or("unknown");
                            let status = row["status"].as_str().unwrap_or("info");
                            let tick = row["tick"].as_u64().unwrap_or(0);
                            trace_box = trace_box.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_color(kit.c("text"))
                                            .child(format!("{prefix} t{tick}: {reason}")),
                                    )
                                    .child(
                                        div().text_color(kit.c("accent")).child(status.to_string()),
                                    ),
                            );
                            shown_rows += 1;
                            if shown_rows >= 8 {
                                break;
                            }
                        }
                    }
                }
                if shown_rows == 0 {
                    trace_box = trace_box.child(
                        "No trace yet. Press Play or Rehearse to inspect why a rule fired or declined.",
                    );
                }
                content = content.child(trace_box);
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
        let panel = panel.children(self.search.clone());
        let heading = |title: &'static str| {
            div()
                .flex_none()
                .py_1()
                .text_color(kit.c("textDim"))
                .child(title)
        };
        let matches = |name: &str, group: &str| {
            name.to_lowercase().contains(&self.query) || group.to_lowercase().contains(&self.query)
        };
        let mut found = false;
        let mut choices = inspector.additions();
        if let Some(actor) = inspector.selected.as_ref().filter(|a| a.render.is_none()) {
            choices.push(("Render", actor.add_render()));
        }
        for (label, command) in choices {
            let group = match label {
                "Brain" => "Behavior",
                "Render" => "Appearance",
                _ => "Physics",
            };
            if !matches(label, group) {
                continue;
            }
            if !found {
                list = list.child(heading("Actor components"));
            }
            found = true;
            let hover = kit.c("hover");
            let scope = self.scope.clone();
            list = list.child(
                div()
                    .id(label)
                    .role(Role::Button)
                    .aria_label(format!("Add {label}"))
                    .tab_index(0)
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_2()
                    .h(px(29.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(div().flex_1().child(label))
                    .child(frame::icon(kit, "plus", 15., "textDim"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(panel) = &mut this.components
                            && panel.scope == scope
                            && panel.open
                        {
                            panel.open = false;
                            panel.search = None;
                            this.focus.focus(window, cx);
                            cx.emit(command.clone());
                            cx.notify();
                        }
                    })),
            );
        }
        for &(group, items) in GROUPS {
            let mut first = true;
            for &(tag, label) in items {
                if !available(tag, inspector.three_d) || !matches(label, group) {
                    continue;
                }
                if first {
                    list = list.child(heading(group));
                    first = false;
                }
                found = true;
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
        if !found {
            list = list.child(
                div()
                    .text_color(kit.c("textDim"))
                    .child("No matching components"),
            );
        }
        panel.child(list)
    }
}

#[cfg(test)]
mod tests;
