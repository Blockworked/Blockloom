//! The draft stays in the inspector. Only Apply replaces the Room's two-way link.
use super::{Backend, Detail, Inspector, PropertyEvent, Spec, StitchPropertyForm, frame, picker};
use blockloom_core::{
    components::ActorComponent,
    pack::validate_continuous_portals,
    physics::doorway3::{DoorSample3, Doorway3, Opening3},
    project::{Actor, Project},
    tilemap::{RoomDoorway3, RoomSpec},
};
use blockstitch_view::property_form::{Input, PropertyForm, Target, What};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

pub(super) struct Portal {
    revision: String,
    project: Project,
    actor: String,
    source: String,
    pub(super) draft: Option<Detail>,
    expired: bool,
    invalid_number: bool,
    quarter: u8,
}

// Apply can run before the focused field emits EditingFinished.
pub(super) fn finish_numbers(
    view: &mut StitchPropertyForm,
    cx: &mut Context<StitchPropertyForm>,
) -> bool {
    for (_, target, _) in view.paint().controls {
        if target.what == What::Number
            && let Some(text) = view.control(&target.key()).and_then(|c| c.read(cx).text())
            && !take_number(&mut view.form, &target, text)
        {
            return false;
        }
    }
    cx.notify();
    true
}

fn take_number(form: &mut PropertyForm, target: &Target, text: String) -> bool {
    if text == PropertyForm::shown_text(target) {
        return true;
    }
    if !text.trim().parse::<f32>().is_ok_and(f32::is_finite) {
        return false;
    }
    if let Some(next) = form.input(target, Input::Text(text)) {
        form.value = next;
    }
    true
}

pub(super) fn sync(current: &mut Option<Portal>, state: &Value) -> bool {
    let revision = state["portal_revision"].as_str().filter(|_| {
        state["paused"] != true
            && state["running"] != true
            && state["project"]["world"]["mode"] == "ThreeD"
    });
    if current.as_ref().map(|p| p.revision.as_str()) == revision
        && current
            .as_ref()
            .is_none_or(|p| state["selected_actor"] == p.actor)
    {
        return false;
    }
    let expired = current.as_ref().is_some_and(|p| p.draft.is_some());
    *current = revision.and_then(|id| Portal::read(state, id, expired));
    true
}

fn room_bounds(actor: &Actor, room: &RoomSpec) -> blockloom_core::tilemap::RoomBounds {
    let pose = actor.placement();
    room.bounds(pose.position, pose.scale3(), false)
}

// Legacy offsets are measured on the positive world axes of an unturned face.
fn legacy_fit(actor: &Actor, lip: Opening3, size: [f32; 2], offset: [f32; 2]) -> [f32; 4] {
    let shift = lip.centre - glam::Vec3::from(actor.placement().position);
    [
        lip.half.x * 2. - size[0],
        lip.half.y * 2. - size[1],
        shift.dot(lip.right.abs()) - offset[0],
        shift.dot(lip.up.abs()) - offset[1],
    ]
}

impl Portal {
    fn read(state: &Value, revision: &str, expired: bool) -> Option<Self> {
        let actor = state["selected_actor"].as_str()?;
        // Preview just the active scene's Rooms. Apply rechecks the full document.
        let p = &state["project"];
        let scene = p["scenes"]
            .as_array()?
            .iter()
            .find(|s| s["id"] == p["active_scene"])?;
        let actors: Vec<_> = p["actors"]
            .as_array()?
            .iter()
            .filter_map(|a| {
                let parts = a["components"].as_array()?;
                parts
                    .iter()
                    .any(|c| c["component"] == "Room")
                    .then(|| json!({"id":a["id"], "name":a["name"], "components":parts}))
            })
            .collect();
        let mut active = json!({"id":p["id"],"scenes":[{
            "id":scene["id"], "name":scene["name"],
            "actors":actors, "world":{"mode":p["world"]["mode"]}
        }]});
        if !p["multiplayer"].is_null() {
            active["multiplayer"] = p["multiplayer"].clone();
        }
        let project: Project = serde_json::from_value(active).ok()?;
        project.actor(actor)?.components.room()?;
        let source = project
            .actors
            .iter()
            .find(|a| {
                a.components.room().is_some_and(|room| {
                    room.doorway_3d.continuous.is_some() && room.doorway_3d.to == actor
                })
            })
            .map_or(actor, |a| &a.id)
            .to_owned();
        Some(Self {
            revision: revision.into(),
            project,
            actor: actor.into(),
            source,
            draft: None,
            expired,
            invalid_number: false,
            quarter: 0,
        })
    }

    fn room(&self) -> &RoomSpec {
        self.project
            .actor(&self.source)
            .unwrap()
            .components
            .room()
            .unwrap()
    }

    pub(super) fn paired(&self) -> bool {
        self.room().doorway_3d.continuous.is_some()
    }

    fn choices(&self) -> Vec<(&str, &str)> {
        self.project
            .actors
            .iter()
            .filter(|a| a.id != self.source && a.components.room().is_some())
            .map(|a| (a.id.as_str(), a.name.as_str()))
            .collect()
    }

    fn initial(&self) -> Value {
        let mut link = self.room().doorway_3d.clone();
        let spec = link.continuous.get_or_insert_default();
        let moving = spec.motion.is_some();
        spec.motion.get_or_insert_default();
        let mut data = json!({"link":link});
        data["link"]["continuous"]["moving"] = moving.into();
        data
    }

    // The switch and its inactive fields exist only in the draft.
    fn draft_link(mut data: Value) -> Result<RoomDoorway3, String> {
        let mut link = data["link"].take();
        let spec = link["continuous"]
            .as_object_mut()
            .ok_or("Invalid portal: open a new draft")?;
        match spec.remove("moving") {
            Some(Value::Bool(true)) if spec.get("motion").is_some_and(Value::is_object) => {}
            Some(Value::Bool(false)) => {
                spec.remove("motion");
            }
            _ => return Err("Missing motion setting: open a new draft".into()),
        }
        serde_json::from_value(link)
            .map_err(|_| "Invalid values: check the opening, rotations and motion".into())
    }

    fn openings(&self, link: &RoomDoorway3) -> Result<Doorway3, String> {
        let a = self.project.actor(&self.source).unwrap();
        let b = self
            .project
            .actor(&link.to)
            .filter(|b| b.id != a.id && b.components.room().is_some())
            .ok_or("No destination: choose a different Room in this scene")?;
        Doorway3::new(
            room_bounds(a, self.room()),
            room_bounds(b, b.components.room().unwrap()),
            link,
        )
        .ok_or_else(|| "Invalid opening: use positive dimensions and finite rotations".into())
    }

    fn proposal(&self, link: RoomDoorway3) -> Result<Value, String> {
        let mut next = self.room().clone();
        next.doorway_3d = link;
        let component = ActorComponent::Room { room: next };
        let mut candidate = self.project.clone();
        candidate
            .actor_mut(&self.source)
            .unwrap()
            .components
            .insert(component.clone());
        validate_continuous_portals(&candidate)?;
        Ok(
            json!({"actorId":self.source,"name":"Room","component":component,
            "separateUndo":true,"portalRevision":self.revision}),
        )
    }

    fn edited(&self, cx: &App) -> Result<RoomDoorway3, String> {
        let Some(draft) = &self.draft else {
            return Ok(self.room().doorway_3d.clone());
        };
        let data = draft
            .schema
            .record(&self.initial(), draft.form.read(cx).form.value.clone());
        Self::draft_link(data)
    }

    fn finish_edit(&mut self, window: &mut Window, cx: &mut Context<Inspector>) -> bool {
        self.invalid_number = self.draft.as_ref().is_some_and(|draft| {
            let valid = draft.form.update(cx, finish_numbers);
            window.blur(cx);
            !valid
        });
        cx.notify();
        !self.invalid_number
    }

    fn preview(&self, link: &RoomDoorway3) -> Result<(f64, DoorSample3), String> {
        let motion = link.continuous.and_then(|spec| spec.motion);
        let t = motion.map_or(0., |m| f64::from(m.period) * f64::from(self.quarter) * 0.25);
        Ok((t, self.openings(link)?.sample(motion, t)))
    }

    fn view_pair(
        &self,
        link: &RoomDoorway3,
        inspector: &Inspector,
        cx: &Context<Inspector>,
    ) -> Result<Div, String> {
        let (time, sample) = self.preview(link)?;
        let door = sample.door;
        let mut body = div().flex().flex_col().gap_1();
        let motion = link.continuous.and_then(|spec| spec.motion);
        if let Some(motion) = motion {
            let mut phases = div().flex().flex_wrap().gap_1();
            for (quarter, label) in [(0, "0%"), (1, "25%"), (2, "50%"), (3, "75%")] {
                phases = phases.child(
                    frame::action_button(
                        &inspector.kit,
                        format!("portal-phase-{quarter}"),
                        label,
                        self.quarter == quarter,
                        true,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(portal) =
                            this.components.as_mut().and_then(|p| p.portal.as_mut())
                            && portal.finish_edit(window, cx)
                        {
                            portal.quarter = quarter;
                        }
                    })),
                );
            }
            body = body
                .child(format!(
                    "Cycle preview   {time:.3} of {:.3} s",
                    motion.period
                ))
                .child(phases);
        }
        for (index, side, id, face, offset) in [
            (0, "A", &self.source, link.face, link.offset),
            (1, "B", &link.to, link.to_face, link.to_offset),
        ] {
            let lip = door.openings[index];
            let room = self.project.actor(id).unwrap();
            let name = &room.name;
            let [width, height] = (lip.half * 2.).to_array();
            let display = |v: f32| if v.abs() < 0.0005 { 0. } else { v };
            let [x, y, z] = lip.centre.to_array().map(display);
            let [nx, ny, nz] = lip.normal.to_array().map(display);
            let [ux, uy, uz] = lip.up.to_array().map(display);
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{side}   {name} ({face:?})")),
                    )
                    .child(format!("Opening   {width:.3} × {height:.3} m"))
                    .child(format!("Center   {x:.3}, {y:.3}, {z:.3} m"))
                    .child(format!("Normal   {nx:.3}, {ny:.3}, {nz:.3}"))
                    .child(format!("Up   {ux:.3}, {uy:.3}, {uz:.3}")),
            );
            if motion.is_some() {
                let [vx, vy, vz] = sample.linear[index].to_array().map(display);
                let [wx, wy, wz] = sample.angular[index]
                    .to_array()
                    .map(f32::to_degrees)
                    .map(display);
                body = body
                    .child(format!("Velocity   {vx:.3}, {vy:.3}, {vz:.3} m/s"))
                    .child(format!("Spin   {wx:.3}, {wy:.3}, {wz:.3} °/s"));
            }
            if link.continuous.is_none() {
                let [w, h, u, v] = legacy_fit(room, lip, link.size, offset);
                if w.abs().max(h.abs()) >= 0.0005 {
                    body = body.child(format!("Size adjusted by {w:+.3}, {h:+.3} m"));
                }
                if u.abs().max(v.abs()) >= 0.0005 {
                    body = body.child(format!("Offsets adjusted by {u:+.3}, {v:+.3} m"));
                }
            }
        }
        Ok(body)
    }

    pub(super) fn view(&self, inspector: &Inspector, cx: &Context<Inspector>) -> Div {
        let kit = &inspector.kit;
        let mut body = div()
            .flex()
            .flex_col()
            .gap_1()
            .pt_2()
            .border_t_1()
            .border_color(kit.c("borderSoft"))
            .text_size(px(12.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Continuous portal"),
            )
            .child(div().text_color(kit.c("textDim")).child(
                "Native single-player pilot. Use a copy with the matching editor and player.",
            ));
        if !Backend::supports_portal_draft(&self.room().doorway_3d) {
            return body.child("This pair requires a different portal editor: open it with its original test build.");
        }
        if self.expired {
            body = body.child("The scene changed: start a new draft to edit this pair.");
        }
        if let Some(draft) = &self.draft {
            body = body
                .child("Draft only. Leave a physical opening in each wall. Turns use world XYZ degrees.")
                .child("Offsets use Z and Y on the sides, X and Z on the floor or ceiling, and X and Y on the front or back.")
                .child(draft.form.clone());
            if draft.form.read(cx).form.value["continuous"]["moving"] == true {
                body = body
                    .child("Both openings move back and forth in world space. Leave room for the full path.")
                    .child("Use a period of 0.5 to 120 s. Each opening allows up to 16 m/s and 180 °/s across all axes.");
            }
        } else if !self.paired() && !self.room().doorway_3d.to.is_empty() {
            body = body.child("Current legacy doorway");
        }
        let link = self.edited(cx);
        let check = if self.draft.is_some() {
            link.clone()
                .and_then(|link| self.proposal(link))
                .map(|_| ())
        } else {
            validate_continuous_portals(&self.project)
        };
        if self.paired() || self.draft.is_some() || !self.room().doorway_3d.to.is_empty() {
            match link.and_then(|link| self.view_pair(&link, inspector, cx)) {
                Ok(geometry) => body = body.child(geometry),
                Err(error) if check.is_ok() => body = body.child(error),
                _ => {}
            }
        }
        if let Err(error) = &check {
            body = body.child(div().text_color(kit.c("danger")).child(error.clone()));
        }
        if self.draft.is_some() && self.invalid_number {
            body = body.child(
                div()
                    .text_color(kit.c("danger"))
                    .child("Invalid number: enter a finite value before applying the pair."),
            );
        }
        if self.source != self.actor {
            return body.child("Select Room A to edit both openings.");
        }
        if let Some(draft) = &self.draft {
            let form = draft.form.clone();
            let apply =
                frame::action_button(kit, "portal-apply", "Apply pair", true, check.is_ok())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let Some(portal) = this.components.as_mut().and_then(|p| p.portal.as_mut())
                        else {
                            return;
                        };
                        if portal.draft.as_ref().is_none_or(|d| d.form != form) {
                            return;
                        }
                        if portal.finish_edit(window, cx)
                            && let Ok(link) = portal.edited(cx)
                            && let Ok(args) = portal.proposal(link)
                        {
                            portal.draft = None;
                            cx.emit(("set_actor_component", args));
                        }
                    }));
            let cancel =
                frame::button(kit, "Cancel", false).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(portal) = this.components.as_mut().and_then(|p| p.portal.as_mut()) {
                        portal.draft = None;
                        cx.notify();
                    }
                }));
            return body.child(div().flex().gap_1().child(apply).child(cancel));
        }
        if !self.paired() && self.choices().is_empty() {
            return body.child("Add a second Room to draft a pair.");
        }
        let label = if self.paired() {
            "Edit pair"
        } else if self.room().doorway_3d.to.is_empty() {
            "Draft a pair"
        } else {
            "Preview conversion"
        };
        body = body.child(frame::button(kit, label, false).on_click(cx.listener(
            |this, _, _, cx| {
                this.draft_portal(cx);
            },
        )));
        if self.paired() {
            let revision = self.revision.clone();
            body = body.child(
                frame::button(kit, "Remove pair", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(portal) =
                            this.components.as_ref().and_then(|p| p.portal.as_ref())
                            && portal.revision == revision
                            && portal.source == portal.actor
                            && let Ok(args) = portal.proposal(RoomDoorway3::default())
                        {
                            cx.emit(("set_actor_component", args));
                        }
                    },
                )),
            );
        }
        body
    }
}

impl Inspector {
    fn draft_portal(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.components.as_mut() else {
            return;
        };
        let Some(portal) = panel.portal.as_mut().filter(|p| p.source == p.actor) else {
            return;
        };
        let schema = Spec::portal(&portal.choices());
        let fields = schema.form(&portal.initial());
        let width = (self.width - 24.).max(176.);
        let form = cx.new(|_| picker::form(&panel.picker, self.kit.clone(), fields, width));
        let edited = cx.subscribe(&form, |this, form, event: &PropertyEvent, cx| {
            let Some(portal) = this.components.as_mut().and_then(|p| p.portal.as_mut()) else {
                return;
            };
            if portal.draft.as_ref().is_some_and(|d| d.form == form) {
                portal.invalid_number = false;
                let PropertyEvent::Changed(value) = event;
                form.update(cx, |form, cx| {
                    form.form.value = value.clone();
                    cx.notify();
                });
                cx.notify();
            }
        });
        portal.expired = false;
        portal.invalid_number = false;
        portal.draft = Some(Detail {
            list: None,
            item: None,
            tag: "Room",
            schema,
            form,
            _edited: edited,
        });
        self.reveal_section("Room");
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ActorComponent, Portal, RoomDoorway3, Spec, Value, json, legacy_fit, sync, take_number,
    };
    use blockloom_core::{physics::sample, project::FrontendView, scene::Mode, wire};
    use blockstitch_view::property_form::{Step, Target, What};

    fn state() -> Value {
        let project = sample::build("doorways", "Relay", Mode::ThreeD).unwrap();
        let hall = project.actors.iter().find(|a| a.name == "Hall").unwrap();
        json!({
            "portal_revision":"a", "selected_actor":hall.id,
            "project":wire::to_wire(&FrontendView {project:&project,actors:true}).unwrap()
        })
    }

    #[test]
    fn apply_reads_the_last_rotation_even_before_the_field_loses_focus() {
        let p = Portal::read(&state(), "a", false).unwrap();
        let spec = Spec::portal(&p.choices());
        let mut draft = p.initial();
        draft["link"]["continuous"]["rotation"][0] = json!(37.);
        let mut form = spec.form(&draft);
        let steps = ["continuous", "rotation", "0"].map(|name| Step::Field(json!({"name":name})));
        let target = Target {
            steps: steps.into(),
            field: json!({"name":"0","type":"number"}),
            value: json!(37.),
            what: What::Number,
        };
        for invalid in ["", "-", "NaN", "1e50"] {
            assert!(!take_number(&mut form, &target, invalid.into()));
            assert_eq!(form.value["continuous"]["rotation"]["0"], 37.);
        }
        assert!(take_number(&mut form, &target, "42".into()));
        let link = spec.record(&draft, form.value);
        assert_eq!(link["link"]["continuous"]["rotation"][0], 42);
    }

    #[test]
    fn portal_form_accepts_an_omitted_link_and_preserves_all_axes() {
        let mut state = state();
        let hall = state["project"]["actors"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|a| a["name"] == "Hall")
            .unwrap();
        let part = hall["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["component"] == "Room")
            .unwrap();
        part["room"].as_object_mut().unwrap().remove("doorway_3d");
        let p = Portal::read(&state, "a", false).unwrap();
        assert_eq!(p.room().doorway_3d, RoomDoorway3::default());
        let choices = p.choices();
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].1, "Shaft");
        let spec = Spec::portal(&choices);
        let draft = p.initial();
        let preview = spec.form(&draft);
        let picker = preview
            .fields
            .iter()
            .find(|field| field["name"] == "to")
            .unwrap();
        assert_eq!(picker["options"], json!([choices[0].0]));
        assert_eq!(picker["ui"]["option_labels"][choices[0].0], "Shaft");
        let mut form = preview.value;
        assert_eq!(form["size"]["0"], 2.);
        assert_eq!(form["size"]["1"], 3.);
        assert_eq!(form["continuous"]["rotation"]["1"], 0.);
        form["to"] = choices[0].0.into();
        form["continuous"]["rotation"]["2"] = json!(37.);
        form["continuous"]["to_rotation"]["1"] = json!(-15.);
        form["offset"]["0"] = json!(0.25);
        form["size"]["1"] = json!(1.5);
        let link = Portal::draft_link(spec.record(&draft, form)).unwrap();
        assert!(link.continuous.unwrap().motion.is_none());
        let [a, b] = p.openings(&link).unwrap().openings;
        assert!((a.normal.y - 37_f32.to_radians().sin()).abs() < 1e-6);
        assert!((b.normal.z + 15_f32.to_radians().sin()).abs() < 1e-6);
        assert_eq!(b.half.to_array(), [1., 0.75]);
        let args = p.proposal(link).unwrap();
        assert_eq!(args["portalRevision"], "a");
        assert_eq!(
            args["component"]["room"]["doorway_3d"]["continuous"]["version"],
            1
        );
        assert_eq!(p.room().doorway_3d, RoomDoorway3::default());
    }

    #[test]
    fn prescribed_motion_previews_both_mouths_and_clears_to_the_static_pair() {
        let mut p = Portal::read(&state(), "a", false).unwrap();
        let schema = Spec::portal(&p.choices());
        let initial = p.initial();
        let mut form = schema.form(&initial).value;
        let link = |value| Portal::draft_link(schema.record(&initial, value)).unwrap();
        let still = link(form.clone());
        assert!(still.continuous.unwrap().motion.is_none());
        form["continuous"]["moving"] = true.into();
        let rates = &mut form["continuous"]["motion"];
        rates["period"] = json!(4.);
        rates["velocity"]["0"] = json!(0.25);
        rates["to_velocity"]["1"] = json!(-0.5);
        rates["angular_velocity"]["0"] = json!(30.);
        rates["to_angular_velocity"]["1"] = json!(-20.);
        let moving = link(form.clone());
        let args = p.proposal(moving.clone()).unwrap();
        let saved = &args["component"]["room"]["doorway_3d"]["continuous"];
        assert!(saved.get("moving").is_none());
        assert_eq!(
            saved["motion"]["to_angular_velocity"],
            json!([0., -20., 0.])
        );
        let (_, start) = p.preview(&moving).unwrap();
        assert_eq!(start.linear[0].x, 0.25);
        assert!((start.angular[1].y.to_degrees() + 20.).abs() < 1e-5);
        p.quarter = 1;
        let (time, peak) = p.preview(&moving).unwrap();
        assert_eq!(time, 1.);
        assert_eq!(peak.door.openings[0].centre.x, -0.3125);
        assert_eq!(peak.door.openings[1].centre.y, -3.375);
        assert!(peak.door.openings[0].up.z > 0.38);
        assert_eq!(peak.linear, [glam::Vec3::ZERO; 2]);
        p.quarter = 2;
        let (_, back) = p.preview(&moving).unwrap();
        assert_eq!(back.linear[0], -start.linear[0]);
        assert_eq!(back.angular[1], -start.angular[1]);
        form["continuous"]["moving"] = false.into();
        assert_eq!(link(form), still);
    }

    #[test]
    fn the_receiver_inspects_the_same_pair_without_owning_a_second_link() {
        let mut state = state();
        let selected = state["selected_actor"].clone();
        let hall = state["project"]["actors"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|a| a["id"] == selected)
            .unwrap();
        let link = &mut hall["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["component"] == "Room")
            .unwrap()["room"]["doorway_3d"];
        link["continuous"] = json!({"version":1, "rotation":[0.,0.,37.], "to_rotation":[0.,0.,0.]});
        let receiver = link["to"].clone();
        let mut panel = None;
        assert!(sync(&mut panel, &state));
        let a = panel.as_ref().unwrap();
        let geometry = a.openings(&a.room().doorway_3d).unwrap();
        state["selected_actor"] = receiver;
        assert!(sync(&mut panel, &state));
        let b = panel.as_ref().unwrap();
        assert_ne!(b.source, b.actor);
        assert!(b.paired());
        assert_eq!(b.openings(&b.room().doorway_3d).unwrap(), geometry);
    }

    #[test]
    fn portal_inspection_uses_the_fitted_legacy_openings_and_expires_on_undo() {
        let mut state = state();
        let mut panel = None;
        assert!(sync(&mut panel, &state));
        let p = panel.as_mut().unwrap();
        let mut hall = p.room().clone();
        hall.depth = 100.;
        hall.doorway_3d.offset[0] = 35.;
        hall.doorway_3d.size = [80., 1.5];
        let target = hall.doorway_3d.to.clone();
        let a = p.project.actor_mut(&p.source).unwrap();
        a.components.insert(ActorComponent::Room { room: hall });
        let b = p.project.actor_mut(&target).unwrap();
        b.components.placement_mut().position[0] = 110.;
        let mut shaft = b.components.room().unwrap().clone();
        shaft.size[0] = 20.;
        b.components.insert(ActorComponent::Room { room: shaft });
        let mut link = p.room().doorway_3d.clone();
        let [a, b] = p.openings(&link).unwrap().openings;
        assert_eq!(a.half.x, 10.);
        assert_eq!(a.half, b.half);
        assert!((a.centre.z - 34.2).abs() < 1e-5);
        let source = p.project.actor(&p.source).unwrap();
        let [w, h, u, v] = legacy_fit(source, a, link.size, link.offset);
        assert_eq!([w, h], [-60., 0.]);
        assert!(u.abs().max(v.abs()) < 1e-5);
        let mut shifted = link.clone();
        shifted.offset[0] = 45.;
        let lip = p.openings(&shifted).unwrap().openings[0];
        assert!((legacy_fit(source, lip, shifted.size, shifted.offset)[2] + 5.).abs() < 1e-5);
        link.continuous = Some(Default::default());
        assert!(p.proposal(link).unwrap_err().contains("outside"));
        assert!(!sync(&mut panel, &state));
        state["portal_revision"] = "b".into();
        assert!(sync(&mut panel, &state));
        assert_eq!(panel.as_ref().unwrap().revision, "b");
        state["paused"] = true.into();
        assert!(sync(&mut panel, &state));
        assert!(panel.is_none());
        state["paused"] = false.into();
        state["portal_revision"] = Value::Null;
        assert!(!sync(&mut panel, &state));
        assert!(panel.is_none());
    }
}
