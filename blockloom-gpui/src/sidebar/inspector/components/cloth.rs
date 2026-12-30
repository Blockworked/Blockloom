//! One staged curtain edit. Only the accepted recipe is ever stored on the actor.
mod grid;
mod spec;

use super::{
    ActorComponent, Detail, Inspector, PropertyEvent, Spec, frame, picker, portals::finish_numbers,
};
use blockloom_core::{physics::cloth::DeformableSurface, scene::Placement};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

pub(super) const TAG: &str = "DeformableSurface";

pub(super) struct Curtain {
    actor: String,
    revision: String,
    tick_seconds: f32,
    targets: Vec<(String, String)>,
    saved: Option<DeformableSurface>,
    submitted: Option<DeformableSurface>,
    pub(super) draft: Option<Detail>,
    brush: grid::Brush,
    blocked: Option<&'static str>,
    invalid_number: bool,
    expired: bool,
    open: bool,
}

fn part<'a>(parts: &'a [Value], name: &str) -> Option<&'a Value> {
    parts.iter().find(|p| p["component"] == name)
}

fn placed(parts: &[Value]) -> bool {
    part(parts, "Parent").is_none_or(|p| p["parent"].as_str().is_none_or(str::is_empty))
        && part(parts, "Place")
            .and_then(|p| serde_json::from_value::<Placement>(p["placement"].clone()).ok())
            .is_some_and(|p| p.scale == 1. && p.stretch == [1.; 3])
}

fn eligible(parts: &[Value]) -> bool {
    !parts.iter().any(|p| {
        matches!(
            p["component"].as_str(),
            Some(
                "Body"
                    | "Rigidbody"
                    | "Collider"
                    | "CharacterController"
                    | "CharacterMotor"
                    | "Constraint"
                    | "Joint"
                    | "Room"
            )
        )
    })
}

pub(super) fn sync(current: &mut Option<Curtain>, state: &Value, parts: &[Value]) -> bool {
    let project = &state["project"];
    let Some(revision) = state["portal_revision"].as_str().filter(|_| {
        state["paused"] != true && state["running"] != true && project["world"]["mode"] == "ThreeD"
    }) else {
        return current.take().is_some();
    };
    let Some(actor) = state["selected_actor"].as_str() else {
        return current.take().is_some();
    };
    if current
        .as_ref()
        .is_some_and(|c| c.revision == revision && c.actor == actor)
    {
        return false;
    }
    if !eligible(parts) && part(parts, TAG).is_none() {
        return current.take().is_some();
    }
    let saved = part(parts, TAG).and_then(|p| serde_json::from_value(p["surface"].clone()).ok());
    let old = current.take().filter(|c| c.actor == actor);
    let expired = old
        .as_ref()
        .is_some_and(|c| c.draft.is_some() && (c.submitted.is_none() || c.submitted != saved));
    let open = old.as_ref().is_some_and(|c| c.open || c.draft.is_some());
    let mut targets = vec![(String::new(), "World".into())];
    let mut blocked = if !placed(parts) {
        Some("Unsupported placement: remove the parent and set scale and axis scale to 1.")
    } else if project["multiplayer"]["enabled"] == true {
        Some("Curtains require a single player: turn off multiplayer in Project settings.")
    } else if project["world"]["fixed_rate"]
        .as_f64()
        .is_some_and(|n| !(30.0..=120.0).contains(&n))
    {
        Some("Curtains need a fixed rate of 30 to 120 Hz: change the rate in World settings.")
    } else {
        None
    };
    for item in project["actors"].as_array().into_iter().flatten() {
        let Some(id) = item["id"].as_str().filter(|id| !id.is_empty()) else {
            continue;
        };
        let Some(parts) = item["components"].as_array() else {
            continue;
        };
        if part(parts, "Room").is_some_and(|p| {
            p["room"]["doorway_3d"]["continuous"].is_null()
                && p["room"]["doorway_3d"]["to"]
                    .as_str()
                    .is_some_and(|to| !to.trim().is_empty())
        }) {
            blocked = Some("Legacy doorway in this scene: choose a continuous portal first.");
        }
        if let Some(cloth) = part(parts, TAG) {
            if cloth["surface"]["target"] == actor {
                blocked = Some(
                    "A curtain uses this actor for its pins: select another actor or change that target first.",
                );
            }
        } else if id != actor && placed(parts) {
            targets.push((id.into(), item["name"].as_str().unwrap_or(id).to_owned()));
        }
    }
    *current = Some(Curtain {
        actor: actor.into(),
        revision: revision.into(),
        tick_seconds: (project["world"]["fixed_rate"].as_f64().unwrap_or(60.) as f32).recip(),
        targets,
        saved,
        blocked,
        expired,
        open,
        submitted: None,
        draft: None,
        brush: Default::default(),
        invalid_number: false,
    });
    true
}

impl Curtain {
    pub(super) fn attached(&self) -> bool {
        self.saved.is_some()
    }

    fn edited(&self, cx: &App) -> Result<(DeformableSurface, bool), String> {
        let Some(draft) = &self.draft else {
            return self.saved.clone().map(|s| (s, true)).ok_or_else(|| {
                "No curtain on this actor: use Add component to start a new draft.".into()
            });
        };
        let mut s = spec::read(&draft.schema, &draft.form.read(cx).form.value)?;
        let mapped = self.brush.layout(&mut s);
        Ok((s, mapped))
    }

    fn validate(&self, s: &DeformableSurface, mapped: bool) -> Result<(), String> {
        if let Some(reason) = self.blocked {
            return Err(reason.into());
        }
        if !mapped {
            return Err(self.brush.resize_hint());
        }
        if !self.targets.iter().any(|(id, _)| *id == s.target) {
            return Err(
                "Invalid pin target: select World or an unparented actor with scale 1.".into(),
            );
        }
        s.validate()?;
        s.interval_limit(self.tick_seconds)?;
        Ok(())
    }

    fn proposal(&self, surface: &DeformableSurface) -> Value {
        let component = ActorComponent::DeformableSurface {
            surface: surface.clone(),
        };
        json!({"actorId":self.actor,"name":TAG,"component":component,
            "portalRevision":self.revision,"separateUndo":true})
    }

    pub(super) fn attach(
        &self,
        body: Stateful<Div>,
        inspector: &Inspector,
        cx: &Context<Inspector>,
    ) -> Stateful<Div> {
        let kit = &inspector.kit;
        if !self.attached() && self.draft.is_none() {
            return body.when(self.expired, |body| body.child(
                div().text_color(kit.c("danger")).child(
                    "The project changed and the curtain draft closed: use Add component to start over."
                )
            ));
        }
        let heading = inspector
            .section(TAG, "Curtain", "grid-3x3", self.open)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(c) = this.curtain_mut() {
                    c.open = !c.open;
                    if c.open {
                        this.reveal_section(TAG);
                    }
                    cx.notify();
                }
            }));
        let body = body.child(heading);
        if !self.open {
            return body;
        }
        let mut content = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .text_size(px(12.));
        if self.expired {
            content = content.child(
                div()
                    .text_color(kit.c("danger"))
                    .child("The project changed: start a new draft before editing the curtain."),
            );
        }
        if self.draft.is_some() {
            content = content.child(div().text_color(kit.c("textDim")).child(
                "Native single-player pilot. Use a project copy. The curtain replaces the actor’s look during Play."
            ));
        }
        let edited = self.edited(cx);
        let check = match &edited {
            Ok((s, mapped)) => {
                let [cols, rows] = s.grid;
                let pins = s.pins.len();
                let target = self
                    .targets
                    .iter()
                    .find(|(id, _)| *id == s.target)
                    .map_or("Missing actor", |(_, name)| name.as_str());
                content = content
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("Stiff canvas   {cols} × {rows} points")),
                    )
                    .child(if *mapped {
                        format!(
                            "Pins   {pins} of {}   {}",
                            cols.saturating_mul(rows),
                            if pins == 0 { "Free" } else { target }
                        )
                    } else {
                        "Choose a pin layout".into()
                    });
                if s.grid.iter().all(|n| (6..=14).contains(n))
                    && s.size.iter().all(|v| *v > 0. && (*v * *v).is_normal())
                {
                    content =
                        content.child(self.grid(s, self.draft.is_some() && *mapped, inspector, cx));
                }
                if self.draft.is_some() {
                    let mut presets = div().flex().gap_1();
                    for (title, top) in [("Top edge", true), ("Free all", false)] {
                        presets = presets.child(
                            frame::action_button(kit, format!("cloth-{title}"), title, false, true)
                                .flex_1()
                                .h(px(27.))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(c) = this.curtain_mut()
                                        && let Ok((surface, _)) = c.edited(cx)
                                    {
                                        c.brush.reset(
                                            surface.grid,
                                            if top { surface.top() } else { vec![] },
                                        );
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    content = content.child(presets).child(if *mapped {
                        div().text_color(kit.c("textDim")).child(
                            "Click or drag to pin. Start on a pin to erase. The actor sits at the top center."
                        )
                    } else {
                        div().text_color(kit.c("danger")).child(self.brush.resize_hint())
                    });
                } else {
                    content =
                        content.child(format!("Size   {:.3} × {:.3} m", s.size[0], s.size[1]));
                }
                self.validate(s, *mapped)
            }
            Err(error) => Err(error.clone()),
        };
        if let Some(draft) = &self.draft {
            content = content.child(draft.form.clone());
            if let Err(error) = &check {
                content = content.child(div().text_color(kit.c("danger")).child(error.clone()));
            }
            if self.invalid_number {
                content = content.child(
                    div()
                        .text_color(kit.c("danger"))
                        .child("Incomplete number: enter a finite value and apply again."),
                );
            }
            let form = draft.form.clone();
            let apply =
                frame::action_button(kit, "cloth-apply", "Apply curtain", true, check.is_ok())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let Some(c) = this
                            .curtain_mut()
                            .filter(|c| c.draft.as_ref().is_some_and(|d| d.form == form))
                        else {
                            return;
                        };
                        c.invalid_number = !form.update(cx, finish_numbers);
                        window.blur(cx);
                        if !c.invalid_number
                            && let Ok((surface, mapped)) = c.edited(cx)
                            && c.validate(&surface, mapped).is_ok()
                        {
                            if c.saved.as_ref() == Some(&surface) {
                                c.draft = None;
                            } else {
                                cx.emit(("set_actor_component", c.proposal(&surface)));
                                c.submitted = Some(surface);
                            }
                        }
                        cx.notify();
                    }));
            let reset = frame::action_button(kit, "cloth-reset", "Reset", false, true)
                .on_click(cx.listener(|this, _, _, cx| this.reset_curtain(cx)));
            let cancel = frame::action_button(kit, "cloth-cancel", "Cancel", false, true).on_click(
                cx.listener(|this, _, _, cx| {
                    if let Some(c) = this.curtain_mut() {
                        c.draft = None;
                        c.submitted = None;
                        cx.notify();
                    }
                }),
            );
            content = content.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(apply)
                    .child(reset)
                    .child(cancel),
            );
        } else {
            let edit = frame::action_button(kit, "cloth-edit", "Edit curtain", false, true)
                .on_click(cx.listener(|this, _, _, cx| this.show_curtain(cx)));
            let revision = self.revision.clone();
            let remove = frame::action_button(kit, "cloth-remove", "Remove", false, true).on_click(
                cx.listener(move |this, _, _, cx| {
                    if let Some(c) = this
                        .curtain_mut()
                        .filter(|c| c.revision == revision && c.attached())
                    {
                        cx.emit((
                            "remove_actor_component",
                            json!({"actorId":c.actor,"name":TAG,"portalRevision":c.revision}),
                        ));
                    }
                }),
            );
            content = content.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .child(edit)
                    .when(self.attached(), |d| d.child(remove)),
            );
        }
        body.child(content)
    }
}

impl Inspector {
    fn curtain_mut(&mut self) -> Option<&mut Curtain> {
        self.components.as_mut()?.curtain.as_mut()
    }

    pub(super) fn show_curtain(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.curtain_mut().filter(|c| c.draft.is_some()) {
            c.open = true;
            self.reveal_section(TAG);
            cx.notify();
        } else {
            self.reset_curtain(cx);
        }
    }

    fn reset_curtain(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.components else {
            return;
        };
        let Some(c) = &mut panel.curtain else {
            return;
        };
        let Some(actor) = &self.selected else {
            return;
        };
        let schema = spec::schema(&c.targets, &actor.layer_names);
        let initial = c.saved.clone().unwrap_or_default();
        let fields = schema.form(&spec::record(&initial));
        let width = (self.width - 24.).max(176.);
        let form = cx.new(|_| picker::form(&panel.picker, self.kit.clone(), fields, width));
        let edited = cx.subscribe(&form, |this, form, event: &PropertyEvent, cx| {
            if let Some(c) = this.curtain_mut()
                && c.draft.as_ref().is_some_and(|d| d.form == form)
            {
                let PropertyEvent::Changed(value) = event;
                form.update(cx, |f, cx| {
                    f.form.value = value.clone();
                    cx.notify();
                });
                c.invalid_number = false;
                c.submitted = None;
                cx.notify();
            }
        });
        c.invalid_number = false;
        c.expired = false;
        c.open = true;
        c.submitted = None;
        c.brush.reset(initial.grid, initial.pins);
        c.draft = Some(Detail {
            list: None,
            item: None,
            tag: TAG,
            schema,
            form,
            _edited: edited,
        });
        self.reveal_section(TAG);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Curtain, DeformableSurface, Value, eligible, json, spec, sync};

    fn snapshot() -> Value {
        json!({"portal_revision":"first","selected_actor":"curtain","project":{
            "world":{"mode":"ThreeD","fixed_rate":60},
            "actors":[
                {"id":"curtain","name":"Fabric","components":[{"component":"Place","placement":{}},{"component":"Look"}]},
                {"id":"rail","name":"Rod","components":[{"component":"Place","placement":{}},{"component":"Rigidbody"}]},
                {"id":"scaled","name":"Large","components":[{"component":"Place","placement":{"scale":2.}}]},
                {"id":"child","name":"Child","components":[{"component":"Place","placement":{}},{"component":"Parent","parent":"rail"}]},
                {"id":"other","name":"Sheet","components":[{"component":"Place","placement":{}},{"component":"DeformableSurface"}]}
            ]
        }})
    }

    fn read(current: &mut Option<Curtain>, state: &Value) -> bool {
        sync(
            current,
            state,
            state["project"]["actors"][0]["components"]
                .as_array()
                .unwrap(),
        )
    }

    #[test]
    fn stopped_three_d_filter_accepts_look_but_excludes_physical_carriers_and_bad_targets() {
        let mut state = snapshot();
        let mut current = None;
        assert!(read(&mut current, &state));
        let curtain = current.as_ref().unwrap();
        assert_eq!(
            curtain.targets,
            [
                (String::new(), "World".to_owned()),
                ("rail".into(), "Rod".into())
            ]
        );
        assert!(!read(&mut current, &state));
        for tag in [
            "Body",
            "Rigidbody",
            "Collider",
            "CharacterController",
            "CharacterMotor",
            "Joint",
            "Constraint",
            "Room",
        ] {
            assert!(!eligible(&[json!({"component":tag})]));
        }
        for key in ["paused", "running"] {
            state[key] = json!(true);
            assert!(read(&mut current, &state));
            assert!(current.is_none());
            state[key] = json!(false);
            assert!(read(&mut current, &state));
        }
        state["project"]["world"]["mode"] = "TwoD".into();
        assert!(read(&mut current, &state));
        assert!(current.is_none());
        state["project"]["world"]["mode"] = "ThreeD".into();
        state["portal_revision"] = Value::Null;
        assert!(!read(&mut current, &state));
        assert!(current.is_none());
    }

    #[test]
    fn curtain_form_keeps_stable_ids_all_layers_pin_order_and_world_units() {
        let mut current = None;
        assert!(read(&mut current, &snapshot()));
        let c = current.as_ref().unwrap();
        let schema = spec::schema(&c.targets, &["Stage".into()]);
        for mask in [0, 1, 0x8000_0001, u32::MAX] {
            let saved = DeformableSurface {
                mask,
                layer: 31,
                target: "rail".into(),
                grid: [7, 11],
                pins: vec![66, 0, 12],
                ..Default::default()
            };
            let mut form = schema.form(&spec::record(&saved));
            assert_eq!(spec::read(&schema, &form.value).unwrap(), saved);
            assert_eq!(form.fields[0]["labels"], json!(["World", "Rod"]));
            assert_eq!(form.fields[0]["options"], json!(["", "rail"]));
            assert_eq!(form.value["grid"]["1"], "11");
            assert_eq!(form.value["layer"], "31");
            form.value["mask"]["32"] = json!(mask & (1 << 31) == 0);
            form.value["size"]["0"] = json!(1.3);
            form.value["wind"]["1"] = json!(-1.25);
            form.value["target"] = "".into();
            form.value["color"] = "#2468AC".into();
            let next = spec::read(&schema, &form.value).unwrap();
            assert_eq!(next.mask, mask ^ (1 << 31));
            assert_eq!(next.wind, [0., -1.25, 0.]);
            assert_eq!(next.size, [1.3, 0.95]);
            assert_eq!(next.color, "#2468AC");
            assert_eq!(next.pins, saved.pins);
            assert!(next.target.is_empty());
            assert!(c.validate(&next, true).is_ok());
            let proposal = c.proposal(&next);
            assert_eq!(proposal["component"]["surface"], json!(next));
            assert_eq!(proposal["portalRevision"], "first");
            assert_eq!(proposal["actorId"], "curtain");
        }
    }

    #[test]
    fn the_same_grid_is_rechecked_when_the_world_rate_changes() {
        let mut current = None;
        let mut state = snapshot();
        let mut surface = DeformableSurface {
            size: [0.07; 2],
            grid: [14; 2],
            ..Default::default()
        };
        surface.pins = surface.top();
        assert!(read(&mut current, &state));
        current.as_ref().unwrap().validate(&surface, true).unwrap();
        state["portal_revision"] = "second".into();
        state["project"]["world"]["fixed_rate"] = 30.into();
        assert!(read(&mut current, &state));
        assert!(
            current
                .as_ref()
                .unwrap()
                .validate(&surface, true)
                .unwrap_err()
                .contains("event budget")
        );
    }

    #[test]
    fn curtain_rechecks_target_and_scene_on_every_document_revision() {
        let mut current = None;
        let mut state = snapshot();
        let surface = DeformableSurface {
            target: "rail".into(),
            ..Default::default()
        };
        assert!(read(&mut current, &state));
        assert!(current.as_ref().unwrap().validate(&surface, true).is_ok());
        assert!(current.as_ref().unwrap().validate(&surface, false).is_err());
        state["portal_revision"] = "second".into();
        state["project"]["actors"][1]["id"] = "another".into();
        assert!(read(&mut current, &state));
        assert!(current.as_ref().unwrap().validate(&surface, true).is_err());
        state["portal_revision"] = "third".into();
        state["project"]["actors"][1]["components"][1] =
            json!({"component":"Room","room":{"doorway_3d":{"to":"curtain"}}});
        assert!(read(&mut current, &state));
        assert!(
            current
                .as_ref()
                .unwrap()
                .validate(&DeformableSurface::default(), true)
                .unwrap_err()
                .contains("doorway")
        );
    }
}
