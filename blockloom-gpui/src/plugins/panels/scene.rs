//! A panel can bind its existing commands to a read-only scene inspection.
use super::*;
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use blockstitch_view::controls::{Control, Slider};
use blockstitch_view::property_form::{Input, Target, What};

#[derive(Default)]
pub(super) struct Inspector {
    owner: Value,
    record: Value,
    latest: Option<u64>,
    sheet: Value,
    form: String,
    expanded: bool,
    slider: Option<Entity<StitchControl>>,
    queued: Option<Task<()>>,
    drag: Option<u64>,
    scrub_to: Option<(f64, Option<u64>)>,
}

pub(super) fn inspector(panel: &Value) -> Option<(usize, &str)> {
    items(panel).iter().enumerate().find_map(|(j, item)| {
        let name = item["command"].as_str()?;
        Some((j, panel["commands"][name]["inspect"].as_str()?))
    })
}

pub(super) fn is_read(call: &Call) -> bool {
    inspector(&call.panel).is_some_and(|(j, _)| j == call.index)
}

fn take_field(form: &mut PropertyForm, target: &Target, value: String) -> Result<(), String> {
    if value == PropertyForm::shown_text(target) {
        return Ok(());
    }
    if target.what == What::Number && !value.trim().parse::<f64>().is_ok_and(f64::is_finite) {
        let name = target.names().join(".");
        return Err(format!(
            "Invalid {name}: enter a finite number before applying"
        ));
    }
    if let Some(next) = form.input(target, Input::Text(value)) {
        form.value = next;
    }
    Ok(())
}

// A click can reach Apply before EditingFinished reaches the last input.
// Read only mounted scalar fields. Keep unedited values at full precision.
pub(super) fn arguments(
    view: &mut StitchPropertyForm,
    cx: &mut Context<StitchPropertyForm>,
) -> Result<Value, String> {
    let mut snapshot = view.form.clone();
    for (_, target, _) in view.paint().controls {
        if matches!(target.what, What::Number | What::Text | What::Multiline)
            && let Some(value) = view.control(&target.key()).and_then(|c| c.read(cx).text())
        {
            take_field(&mut snapshot, &target, value)?;
        }
    }
    Ok(snapshot.value)
}

fn binding(panel: &Value, action: &Value) -> Option<Call> {
    let name = action["command"].as_str()?;
    let j = items(panel).iter().position(|i| i["command"] == name)?;
    if panel["commands"][name].is_null() || output(panel, j) || !action["args"].is_object() {
        return None;
    }
    Some(Call::new(panel, j, action["args"].clone()))
}

impl Inspector {
    pub(super) fn refresh(
        &mut self,
        state: &Value,
        panels: &[Value],
        playing: bool,
    ) -> Option<Call> {
        let Some((panel, (j, name))) = panels.iter().find_map(|p| Some((p, inspector(p)?))) else {
            *self = Self::default();
            return None;
        };
        let owner = rows(&state["project"]["actors"]).iter().find_map(|a| {
            let id = a["id"].as_str()?;
            Some((id, records::record(state, Some(id), name)?))
        });
        let Some((id, record)) = owner.filter(|_| !playing) else {
            *self = Self::default();
            return None;
        };
        let key = json!([
            state["project_path"],
            state["project"]["active_scene"],
            name,
            id
        ]);
        if self.owner != key {
            *self = Self {
                owner: key,
                ..Default::default()
            };
        } else if record == &self.record {
            return None;
        }
        self.record = record.clone();
        self.latest = None;
        Some(Call::new(panel, j, json!({})))
    }

    pub(super) fn submitted(&mut self, call: &Call, token: u64) {
        if is_read(call) {
            self.latest = Some(token);
        }
    }

    pub(super) fn is_current(&self, call: &Call, token: u64) -> bool {
        is_read(call) && self.latest == Some(token)
    }

    pub(super) fn set(&mut self, sheet: &Value) {
        self.sheet = sheet.clone();
        if self.form.is_empty() || rows(&sheet["hide"]).contains(&json!(self.form)) {
            self.form = text(&sheet["initial"]).to_string();
        }
    }

    pub(super) fn preset(&self, panel: &Value, index: usize) -> Value {
        if inspector(panel).is_none() {
            return Value::Null;
        }
        self.sheet["defaults"][text(&items(panel)[index]["command"])].clone()
    }

    pub(super) fn shows(&self, panel: &Value, index: usize) -> bool {
        let Some((_, component)) = inspector(panel) else {
            return true;
        };
        let item = &items(panel)[index];
        if self.owner.is_null()
            && panel["commands"]
                .as_object()
                .is_some_and(|commands| commands.values().any(|c| c["attaches"] == component))
        {
            return item["kind"] == "text"
                || panel["commands"][text(&item["command"])]["attaches"] == component;
        }
        !self.sheet.is_object() || item["command"] == self.form
    }
}

fn button(
    kit: &blockstitch_gpui::controls::Kit,
    id: String,
    label: String,
    active: bool,
) -> Stateful<Div> {
    let hover = kit.c("hover");
    div()
        .id(SharedString::from(id))
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .cursor_pointer()
        .rounded(px(5.))
        .border_1()
        .border_color(kit.c(if active { "accent" } else { "border" }))
        .px_2()
        .py_1()
        .bg(kit.c("panel"))
        .hover(move |e| e.bg(hover))
        .child(label)
}

impl Plugins {
    pub(in crate::plugins) fn scene_slider_focused(&self, window: &Window, cx: &App) -> bool {
        self.panels
            .scene
            .slider
            .as_ref()
            .is_some_and(|slider| slider.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(in crate::plugins) fn scene_slider(
        &mut self,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending = self.action_pending();
        let scene = &mut self.panels.scene;
        let s = &scene.sheet["slider"];
        let (Some(value), Some(from), Some(to)) =
            (s["value"].as_f64(), s["min"].as_f64(), s["max"].as_f64())
        else {
            return;
        };
        if from >= to || !(from..=to).contains(&value) || !(to - from).is_finite() {
            return;
        }
        let control = Slider {
            value,
            from,
            to,
            step_size: 1.,
            ..Default::default()
        };
        if scene.slider.is_none() {
            let slider = cx.new(|cx| {
                let mut view = StitchControl::new(
                    Control::Slider(control.clone()),
                    self.kit.clone(),
                    window,
                    cx,
                );
                view.set_accessible_name(Some(text(&s["label"]).to_owned()), cx);
                view
            });
            cx.subscribe(&slider, |this, source, event: &ControlEvent, cx| {
                let scene = &mut this.panels.scene;
                if let ControlEvent::Moved(value) = event
                    && scene.slider.as_ref() == Some(&source)
                {
                    scene.scrub_to = Some((*value, scene.drag));
                    if scene.queued.is_some() {
                        return;
                    }
                    // Coalesce pointer samples and keep the final release even during a reload.
                    scene.queued = Some(cx.spawn(async move |this, cx| {
                        loop {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(40))
                                .await;
                            if this
                                .update(cx, |this, cx| {
                                    if this.action_pending() {
                                        return false;
                                    }
                                    if let Some((value, drag)) = this.panels.scene.scrub_to.take() {
                                        this.scrub(value, drag, cx);
                                    }
                                    true
                                })
                                .unwrap_or(true)
                            {
                                break;
                            }
                        }
                    }));
                }
            })
            .detach();
            scene.slider = Some(slider);
        }
        if let Some(view) = &scene.slider {
            let queued = pending || scene.queued.is_some();
            view.update(cx, |v, _| {
                v.size = Some(((width - 54.).clamp(100., 600.), 26.));
                if !queued && let Control::Slider(slider) = &mut v.control {
                    slider.from = control.from;
                    slider.to = control.to;
                    slider.value = control.value;
                }
            });
        }
    }

    fn scrub(&mut self, value: f64, drag: Option<u64>, cx: &mut Context<Self>) {
        self.panels.scene.queued = None;
        let Some(panel) = self.panels.definitions.get(self.panels.selected) else {
            return;
        };
        let s = &self.panels.scene.sheet["slider"];
        if !self.panels.playing
            && let Some(mut call) = binding(panel, s)
            && let Some(field) = s["field"].as_str()
            && call.args.get(field).is_some()
            && s["value"].as_f64() != Some(value)
        {
            call.args[field] = json!(value);
            call.scene_drag = drag;
            self.start(Request::Panel(call), cx);
        }
    }

    pub(super) fn scene_panel(
        &self,
        panel: &Value,
        column: Option<f64>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let (index, _) = inspector(panel)?;
        let scene = &self.panels.scene;
        let sheet = &scene.sheet;
        if !sheet.is_object() {
            return None;
        }
        let mut group = div()
            .when(column.is_none(), |g| g.w_full())
            .when_some(column, |g, width| g.w(px(width as f32)))
            .flex()
            .flex_col()
            .gap_1()
            .child(heading(text(&sheet["title"]).to_owned()))
            .when_some(scene.slider.clone(), |group, slider| {
                group.child(
                    div()
                        .capture_any_mouse_down(cx.listener(
                            |this, event: &MouseDownEvent, _, _| {
                                if event.button == MouseButton::Left {
                                    use std::sync::atomic::{AtomicU64, Ordering};
                                    static NEXT: AtomicU64 = AtomicU64::new(1);
                                    this.panels.scene.drag =
                                        Some(NEXT.fetch_add(1, Ordering::Relaxed));
                                }
                            },
                        ))
                        .capture_key_down(cx.listener(|this, _, _, _| {
                            this.panels.scene.drag = None;
                        }))
                        .child(slider),
                )
            });
        let buttons = |name: &str| {
            let mut row = div().flex().flex_wrap().gap_1();
            for (i, item) in rows(&sheet[name]).iter().take(256).enumerate() {
                let Some(call) = binding(panel, item) else {
                    continue;
                };
                row = row.child(
                    button(
                        &self.kit,
                        format!("{name}-{i}"),
                        text(&item["label"]).to_string(),
                        item["active"] == true,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start(
                            Request::Panel(Call::new(&call.panel, call.index, call.args.clone())),
                            cx,
                        );
                    })),
                );
            }
            row
        };
        let mut actions = buttons("actions");
        let count = rows(&sheet["rows"]).len();
        if count > 0 {
            let label = if scene.expanded {
                "Hide list"
            } else {
                "Show list"
            };
            actions = actions.child(
                button(
                    &self.kit,
                    "toggle-list".into(),
                    format!("{label} ({count})"),
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.panels.scene.expanded = !this.panels.scene.expanded;
                    cx.notify();
                })),
            );
        }
        group = group
            .child(actions)
            .child(self.note(text(&sheet["detail"]).to_owned(), false));
        if let Some(note) = sheet["details"][&scene.form].as_str() {
            group = group.child(self.note(note.to_owned(), false));
        }
        let mut tabs = div().flex().flex_wrap().gap_1();
        for (j, item) in items(panel).iter().enumerate() {
            let Some(name) = item["command"].as_str() else {
                continue;
            };
            if j == index
                || panel["commands"][name]["attaches"].is_string()
                || rows(&sheet["hide"]).iter().any(|n| n == name)
            {
                continue;
            }
            let key = name.to_string();
            tabs = tabs.child(
                button(
                    &self.kit,
                    format!("form-{j}"),
                    text(&item["label"]).to_string(),
                    scene.form == name,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.panels.scene.form = key.clone();
                    cx.notify();
                })),
            );
        }
        Some(
            group
                .child(tabs)
                .when(count > 0 && scene.expanded, |g| g.child(buttons("rows"))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Inspector, PropertyForm, Target, What, binding, take_field};
    use blockstitch_view::property_form::Step;
    use serde_json::{Value, json};

    #[test]
    fn apply_reads_both_angles_and_the_last_typed_name() {
        let mut form = PropertyForm::new(
            Vec::new(),
            json!({"object":"A","angle":15,"degrees":0,"x":1.23456789}),
        );
        let field = |name: &str, what, value| {
            let schema = json!({"name":name,"type":if what == What::Text {"text"} else {"number"}});
            Target {
                steps: vec![Step::Field(schema.clone())],
                field: schema,
                value,
                what,
            }
        };
        let x = field("x", What::Number, form.value["x"].clone());
        take_field(&mut form, &x, PropertyForm::shown_text(&x)).unwrap();
        for (name, old, value) in [("angle", 15, "45"), ("degrees", 0, "30")] {
            let target = field(name, What::Number, json!(old));
            for bad in ["", "-", "NaN", "1e999"] {
                assert!(take_field(&mut form, &target, bad.into()).is_err());
                assert_eq!(form.value[name], old);
            }
            take_field(&mut form, &target, value.into()).unwrap();
        }
        take_field(
            &mut form,
            &field("object", What::Text, json!("A")),
            "B".into(),
        )
        .unwrap();
        assert_eq!(form.value["object"], "B");
        assert_eq!(form.value["angle"].as_f64(), Some(45.));
        assert_eq!(form.value["degrees"].as_f64(), Some(30.));
        assert_eq!(form.value["x"], 1.23456789);
    }

    fn panel() -> Value {
        json!({"plugin":"org.example.space",
        "panel":{"items":[
            {"kind":"command","command":"add"},{"kind":"command","command":"list"},
            {"kind":"command","command":"place"}
        ]},
        "commands":{
            "add":{"attaches":"org.example.space/Shapes","args":[]},
            "list":{"inspect":"org.example.space/Shapes","args":[]},
            "place":{"args":[{"name":"name","type":"text","default":""}]}
        }})
    }

    #[test]
    fn inspect_only_current_component_and_rebind_after_undo() {
        let panels = [panel()];
        let mut scene = Inspector::default();
        let mut state = json!({"project":{"actors":[{"id":"X","components":[]}]}});
        assert!(scene.refresh(&state, &panels, false).is_none());
        assert!(scene.shows(&panels[0], 0));
        assert!(!scene.shows(&panels[0], 2));
        let record = json!({"plugin":"org.example.space","type_id":"Shapes","payload":{"p":1}});
        state["project"]["actors"][0]["components"] =
            json!([{"component":"Plugin","record":record}]);
        let a = scene.refresh(&state, &panels, false).unwrap();
        scene.submitted(&a, 8);
        assert!(scene.is_current(&a, 8));
        scene.set(&json!({"initial":"place","defaults":{"place":{"name":"A"}}}));
        assert!(scene.shows(&panels[0], 2));
        assert_eq!(scene.preset(&panels[0], 2), json!({"name":"A"}));
        assert!(scene.refresh(&state, &panels, false).is_none());
        let mut changed = state.clone();
        changed["project"]["actors"][0]["components"][0]["record"]["payload"]["p"] = json!(2);
        assert!(scene.refresh(&changed, &panels, false).is_some());
        assert!(!scene.is_current(&a, 8));
        assert!(scene.refresh(&state, &panels, false).is_some());
        assert!(scene.refresh(&state, &panels, true).is_none());
        assert_eq!(scene.sheet, Value::Null);
    }

    #[test]
    fn sheet_actions_only_call_own_declared_buttons() {
        assert!(binding(&panel(), &json!({"command":"project/delete","args":{}})).is_none());
        assert!(binding(&panel(), &json!({"command":"place","args":[]})).is_none());
        let mut call = binding(&panel(), &json!({"command":"place","args":{"name":"B"}})).unwrap();
        assert_eq!(call.command().1["command"], "org.example.space/place");
        assert!(call.command().1.get("_scene_drag").is_none());
        call.scene_drag = Some(17);
        let (_, request) = call.command();
        assert_eq!(request["_scene_drag"], 17);
        assert_eq!(request["args"], json!({"name":"B"}));
    }
}
