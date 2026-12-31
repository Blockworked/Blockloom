//! Physics edits replace a whole component. Keep the backend snapshot, including
//! hidden axes and project-specific material data, until the next patch arrives.
mod brain;
mod layers;
mod linked;
pub(super) use linked::LinkKind;
use linked::Linked;
pub(super) use linked::parts;

use super::{Command, Inspector, Kit, player::Kind};
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use blockstitch_view::property_form::{PropertyForm, shown};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Part {
    Body(Value),
    Rigidbody(Value),
    Collider(Value),
    Player(Kind, Value),
    Linked(Linked),
}

impl Part {
    pub(super) fn read(component: &Value) -> Option<Self> {
        match component["component"].as_str()? {
            "Body" => Some(Self::Body(component["physics"].clone())),
            "Rigidbody" => Some(Self::Rigidbody(component["rigidbody"].clone())),
            "Collider" => Some(Self::Collider(component["collider"].clone())),
            name => Kind::ALL
                .into_iter()
                .find(|k| k.tag() == name)
                .map(|k| Self::Player(k, component[k.key()].clone())),
        }
    }

    fn key(&self) -> &str {
        match self {
            Self::Player(kind, _) => kind.tag(),
            Self::Linked(link) => &link.key,
            Self::Body(_) => "Body",
            Self::Rigidbody(_) => "Rigidbody",
            Self::Collider(c) => c["id"].as_str().unwrap_or_default(),
        }
    }

    pub(super) fn form(&self, three_d: bool) -> PropertyForm {
        let mut rows = Rows::default();
        match self {
            Self::Player(kind, spec) => return kind.form(spec, three_d),
            Self::Linked(link) => link.rows(&mut rows, three_d),
            Self::Body(body) => rows.legacy(body, three_d),
            Self::Rigidbody(body) => rows.rigidbody(body, three_d),
            Self::Collider(c) => rows.collider(c, three_d),
        }
        rows.fields.iter_mut().for_each(super::label_choices);
        let mut form = PropertyForm::new(rows.fields, rows.values);
        form.label_width = 91.;
        form
    }

    fn inspector_form(&self, three_d: bool, layers: &[String], controller: bool) -> PropertyForm {
        let mut form = self.named_form(three_d, layers);
        if controller
            && matches!(self, Self::Rigidbody(_))
            && let Some(field) = form.fields.iter_mut().find(|f| f["name"] == "body_type")
            && let Some(types) = field["options"].as_array_mut()
        {
            types.retain(|t| t != "Dynamic");
        }
        form
    }

    pub(super) fn remove(&self, actor: &str) -> Command {
        match self {
            Self::Player(kind, _) => kind.remove(actor),
            Self::Linked(link) => link.remove(actor),
            Self::Body(_) => (
                "remove_actor_component",
                json!({"actorId":actor, "name":"Body"}),
            ),
            Self::Rigidbody(_) => ("remove_rigidbody", json!({"actorId":actor})),
            Self::Collider(c) => ("remove_collider", json!({"colliderId":c["id"]})),
        }
    }

    #[cfg(test)]
    pub(super) fn command(&self, actor: &str, before: &Value, after: &Value) -> Option<Command> {
        self.edited(before, after).map(|part| part.save(actor))
    }

    fn edited(&self, before: &Value, after: &Value) -> Option<Self> {
        // Each property event carries one edit. Ignore a blur on a rounded display value.
        let (path, value) = after.as_object()?.iter().find(|(k, v)| {
            before[*k] != **v
                && !(v.is_number()
                    && before[*k].is_number()
                    && shown(Some(v)) == shown(Some(&before[*k])))
        })?;
        let mut next = match self {
            Self::Linked(link) => return link.edited(path, value).map(Self::Linked),
            Self::Body(spec)
            | Self::Rigidbody(spec)
            | Self::Collider(spec)
            | Self::Player(_, spec) => spec.clone(),
        };
        let enabled = value.as_bool().unwrap_or(false);
        match path.as_str() {
            "mass_mode" => {
                next["mass"] = if value == "Density" {
                    json!({"mode":"Density","density":1})
                } else {
                    json!({"mode":"Explicit","mass":1})
                };
            }
            "custom_center" => {
                next["center_of_mass"] = if enabled {
                    json!([0, 0, 0])
                } else {
                    Value::Null
                };
                if enabled && next["inertia"].is_null() {
                    next["inertia"] = json!([1, 1, 1]);
                }
            }
            "custom_inertia" => {
                next["inertia"] = if enabled {
                    json!([1, 1, 1])
                } else {
                    Value::Null
                };
            }
            "shape" => next["geometry"] = geometry(value.as_str()?)?,
            "material" => {
                next["material"] = match value.as_str()? {
                    "Default" => json!({"kind":"Default"}),
                    "Project material" => return None,
                    name => json!({"kind":"BuiltIn","name":name}),
                };
            }
            "friction" if matches!(self, Self::Collider(_)) => {
                next["material_overrides"]["dynamic_friction"] = value.clone();
                next["material_overrides"]["static_friction"] = value.clone();
            }
            "bounce" => next["material_overrides"]["bounciness"] = value.clone(),
            "one_way" if enabled => {
                next["trigger"] = false.into();
                next["one_way"] = true.into();
            }
            "trigger" if enabled => {
                next["one_way"] = false.into();
                next["trigger"] = true.into();
            }
            path if path.starts_with('/') => *next.pointer_mut(path)? = value.clone(),
            path => next[path] = value.clone(),
        }
        Some(match self {
            Self::Linked(_) => unreachable!(),
            Self::Player(kind, _) => Self::Player(*kind, next),
            Self::Body(_) => Self::Body(next),
            Self::Rigidbody(_) => Self::Rigidbody(next),
            Self::Collider(_) => Self::Collider(next),
        })
    }

    fn save(&self, actor: &str) -> Command {
        match self {
            Self::Player(kind, next) => kind.save(actor, next),
            Self::Linked(link) => link.save(actor),
            Self::Body(next) => (
                "set_actor_component",
                json!({"actorId":actor,"name":"Body",
                "component":{"component":"Body","physics":next}}),
            ),
            Self::Rigidbody(next) => ("set_rigidbody", json!({"actorId":actor,"rigidbody":next})),
            Self::Collider(next) => ("set_collider", json!({"collider":next})),
        }
    }
}

fn geometry(label: &str) -> Option<Value> {
    let shape = match label {
        "Follows look" => return Some(json!({"kind":"FromLook"})),
        "Rectangle" => json!({"kind":"Rect","size":[60,60]}),
        "Circle" => json!({"kind":"Circle","radius":30}),
        "Capsule 2D" => json!({"kind":"Capsule2d","size":[40,80],"horizontal":false}),
        "Box" => json!({"kind":"Box","size":[1,1,1]}),
        "Sphere" => json!({"kind":"Sphere","radius":0.5}),
        "Capsule" => json!({"kind":"Capsule","radius":0.5,"height":2,"axis":"Y"}),
        "Edge" => json!({"kind":"Edge","a":[-30,0],"b":[30,0]}),
        _ => return None,
    };
    Some(json!({"kind":"Shape","shape":shape}))
}

pub(super) fn add(actor: &str, three_d: bool, collider: bool) -> Command {
    if collider {
        let shape = if three_d { "Box" } else { "Rectangle" };
        (
            "add_collider",
            json!({"actorId":actor,"collider":{"geometry":geometry(shape)}}),
        )
    } else {
        (
            "set_rigidbody",
            json!({"actorId":actor,"rigidbody":{"body_type":"Dynamic"}}),
        )
    }
}

#[derive(Default)]
struct Rows {
    fields: Vec<Value>,
    values: Value,
}

impl Rows {
    fn field(&mut self, key: &str, title: &str, value: &Value, kind: &str) -> &mut Value {
        self.values[key] = value.clone();
        self.fields
            .push(json!({"name":key, "ui":{"label":title}, "type":kind}));
        self.fields.last_mut().unwrap()
    }

    fn choice(&mut self, key: &str, title: &str, value: &Value, options: &[&str]) {
        self.field(key, title, value, "choice")["options"] = json!(options);
    }

    fn number(&mut self, key: &str, title: &str, value: &Value, min: Option<f32>) {
        self.field(key, title, value, "number")["min"] = json!(min);
    }

    fn optional(&mut self, key: &str, title: &str, value: &Value, default: f32) {
        let field = self.field(key, title, value, "optional");
        field["inner"] = json!({"type":"number","min":0});
        if key == "bounce" {
            field["inner"]["max"] = 1.into();
        }
        field["default"] = json!(default);
    }

    fn axes(&mut self, path: &str, label: &str, vector: &Value, axes: &[usize], min: Option<f32>) {
        for &i in axes {
            let axis = ["X", "Y", "Z"][i];
            self.number(
                &format!("{path}/{i}"),
                &format!("{label} {axis}"),
                &vector[i],
                min,
            );
        }
    }

    fn legacy(&mut self, b: &Value, three_d: bool) {
        self.choice(
            "body",
            "Kind",
            &b["body"],
            &["None", "Static", "Dynamic", "Kinematic"],
        );
        if b["body"] == "None" {
            return;
        }
        self.number("gravity_scale", "Gravity ×", &b["gravity_scale"], None);
        self.number("restitution", "Bounce", &b["restitution"], Some(0.));
        self.number("friction", "Friction", &b["friction"], Some(0.));
        self.number("density", "Density", &b["density"], Some(0.0001));
        self.optional("mass", "Mass (kg)", &b["mass"], 1.);
        self.field("lock_rotation", "Upright", &b["lock_rotation"], "bool");
        self.field("trigger", "Trigger", &b["trigger"], "bool");
        if !three_d && b["body"] == "Static" {
            self.field("one_way", "One-way", &b["one_way"], "bool");
        }
        if b["body"] == "Kinematic" {
            self.field(
                "character_controller",
                "Controller",
                &b["character_controller"],
                "bool",
            );
        }
        self.field("collision_layer", "Layer", &b["collision_layer"], "choice")["options"] =
            json!((1..=8).collect::<Vec<_>>());
    }

    fn rigidbody(&mut self, b: &Value, three_d: bool) {
        let types: &[&str] = if three_d {
            &["Dynamic", "Kinematic"]
        } else {
            &["Dynamic", "Kinematic", "Static"]
        };
        self.choice("body_type", "Body type", &b["body_type"], types);
        if !three_d {
            self.field("simulated", "Simulated", &b["simulated"], "bool");
        }
        let mass = &b["mass"];
        let density = mass["mode"] == "Density";
        self.choice(
            "mass_mode",
            "Mass from",
            &json!(if density { "Density" } else { "Mass" }),
            &["Mass", "Density"],
        );
        if density {
            self.number("/mass/density", "Density", &mass["density"], Some(0.0001));
        } else {
            self.number("/mass/mass", "Mass (kg)", &mass["mass"], Some(0.0001));
        }
        self.number("linear_damping", "Drag", &b["linear_damping"], Some(0.));
        self.number(
            "angular_damping",
            "Angular drag",
            &b["angular_damping"],
            Some(0.),
        );
        self.field("use_gravity", "Use gravity", &b["use_gravity"], "bool");
        if b["use_gravity"] == true {
            self.number("gravity_scale", "Gravity ×", &b["gravity_scale"], None);
        }
        self.choice(
            "interpolation",
            "Interpolate",
            &b["interpolation"],
            &["None", "Interpolate", "Extrapolate"],
        );
        let modes: &[&str] = if three_d {
            &[
                "Discrete",
                "Continuous",
                "ContinuousDynamic",
                "ContinuousSpeculative",
            ]
        } else {
            &["Discrete", "Continuous"]
        };
        self.choice(
            "collision_detection",
            "Detection",
            &b["collision_detection"],
            modes,
        );
        let axes: &[usize] = if three_d { &[0, 1, 2] } else { &[0, 1] };
        for (key, label, axes) in [
            ("freeze_position", "Lock pos.", axes),
            (
                "freeze_rotation",
                "Lock rot.",
                if three_d { axes } else { &[2] },
            ),
        ] {
            for &i in axes {
                let axis = ["X", "Y", "Z"][i];
                self.field(
                    &format!("/constraints/{key}/{i}"),
                    &format!("{label} {axis}"),
                    &b["constraints"][key][i],
                    "bool",
                )["ui"]["group"] = "Constraints".into();
            }
        }
        let advanced = self.fields.len();
        let center = !b["center_of_mass"].is_null();
        self.field("custom_center", "Set centre", &json!(center), "bool");
        if center {
            self.axes(
                "/center_of_mass",
                "Centre",
                &b["center_of_mass"],
                axes,
                None,
            );
        } else {
            self.field(
                "custom_inertia",
                "Set inertia",
                &json!(!b["inertia"].is_null()),
                "bool",
            );
        }
        if !b["inertia"].is_null() {
            self.axes(
                "/inertia",
                "Inertia",
                &b["inertia"],
                if three_d { axes } else { &[0] },
                Some(0.0001),
            );
        }
        self.number(
            "max_linear_velocity",
            "Max speed",
            &b["max_linear_velocity"],
            Some(0.01),
        );
        if three_d {
            self.number(
                "max_angular_velocity",
                "Max spin",
                &b["max_angular_velocity"],
                Some(0.01),
            );
        }
        self.number(
            "sleep_threshold",
            "Sleep below",
            &b["sleep_threshold"],
            Some(0.),
        );
        self.number(
            "max_depenetration_velocity",
            "Push-out",
            &b["max_depenetration_velocity"],
            Some(0.),
        );
        let passes = self.field(
            "solver_iterations",
            "Solver passes",
            &b["solver_iterations"],
            "optional",
        );
        passes["inner"] = json!({"type":"int","min":1,"max":255});
        passes["default"] = json!(1);
        for f in &mut self.fields[advanced..] {
            f["ui"]["advanced"] = true.into();
        }
    }

    fn collider(&mut self, c: &Value, three_d: bool) {
        self.field("name", "Name", &c["name"], "text");
        self.field("enabled", "Enabled", &c["enabled"], "bool");
        self.field("trigger", "Trigger", &c["trigger"], "bool");
        self.field("queryable", "In queries", &c["queryable"], "bool");
        if !three_d {
            self.field("one_way", "One-way", &c["one_way"], "bool");
        }
        let shape = &c["geometry"]["shape"];
        let label = match shape["kind"].as_str() {
            None => "Follows look",
            Some("Rect") => "Rectangle",
            Some("Capsule2d") => "Capsule 2D",
            Some(kind) => kind,
        };
        let mut choices = if three_d {
            vec!["Follows look", "Box", "Sphere", "Capsule"]
        } else {
            vec!["Follows look", "Rectangle", "Circle", "Capsule 2D", "Edge"]
        };
        if !choices.contains(&label) {
            choices.push(label);
        }
        self.choice("shape", "Shape", &json!(label), &choices);
        let axes: &[usize] = if three_d { &[0, 1, 2] } else { &[0, 1] };
        if shape["size"].is_array() {
            self.axes(
                "/geometry/shape/size",
                "Size",
                &shape["size"],
                axes,
                Some(0.001),
            );
        }
        if shape["radius"].is_number() {
            self.number(
                "/geometry/shape/radius",
                "Radius",
                &shape["radius"],
                Some(0.001),
            );
        }
        match label {
            "Capsule" => {
                self.number(
                    "/geometry/shape/height",
                    "Height",
                    &shape["height"],
                    Some(0.001),
                );
                self.choice(
                    "/geometry/shape/axis",
                    "Axis",
                    &shape["axis"],
                    &["X", "Y", "Z"],
                );
            }
            "Capsule 2D" => {
                self.field(
                    "/geometry/shape/horizontal",
                    "Sideways",
                    &shape["horizontal"],
                    "bool",
                );
            }
            "Edge" => {
                self.axes("/geometry/shape/a", "From", &shape["a"], axes, None);
                self.axes("/geometry/shape/b", "To", &shape["b"], axes, None);
            }
            _ => {}
        }
        self.axes("/center", "Centre", &c["center"], axes, None);
        self.axes(
            "/rotation",
            "Rotation (°)",
            &c["rotation"],
            if three_d { axes } else { &[2] },
            None,
        );
        let mut materials = vec!["Default", "Ice", "Rubber", "No Bounce"];
        let material = match c["material"]["kind"].as_str() {
            Some("BuiltIn") => c["material"]["name"].as_str().unwrap_or("Default"),
            Some("Asset") => {
                materials.push("Project material");
                "Project material"
            }
            _ => "Default",
        };
        self.choice("material", "Material", &json!(material), &materials);
        // In 2D surface properties come from the material. Overrides are 3D only.
        if three_d {
            self.optional(
                "friction",
                "Friction",
                &c["material_overrides"]["dynamic_friction"],
                0.5,
            );
            self.optional(
                "bounce",
                "Bounce",
                &c["material_overrides"]["bounciness"],
                0.,
            );
        }
        self.field("layer", "Layer", &c["layer"], "choice")["options"] =
            json!((1..=32).collect::<Vec<_>>());
        self.optional("contact_offset", "Contact offset", &c["contact_offset"], 0.);
    }
}

pub(super) struct Card {
    form: Entity<StitchPropertyForm>,
    expanded: bool,
    layers_open: bool,
    _subscription: Subscription,
}

impl Card {
    pub(super) fn set_width(&self, width: f64, cx: &mut Context<Inspector>) {
        self.form.update(cx, |f, cx| {
            f.width = width;
            cx.notify();
        });
    }
}

impl Inspector {
    pub(super) fn sync_physics(&mut self, old: Option<&super::Selection>, cx: &mut Context<Self>) {
        let Some(actor) = &self.selected else {
            self.cards.clear();
            return;
        };
        let old = old.filter(|old| old.id == actor.id);
        if old
            .is_some_and(|old| old.physics == actor.physics && old.layer_names == actor.layer_names)
        {
            return;
        }
        let controller = actor.has(Kind::Controller);
        let make_form =
            |part: &Part| part.inspector_form(self.three_d, &actor.layer_names, controller);
        let mut previous = std::mem::take(&mut self.cards);
        let mut reveal = None;
        for component in &actor.physics {
            let key = component.key().to_owned();
            if let Some(old) = old
                && let Some(card) = previous.remove(&key)
            {
                if !old.physics.contains(component)
                    || old.layer_names != actor.layer_names
                    || old.has(Kind::Controller) != controller
                {
                    let update = make_form(component);
                    card.form.update(cx, |f, cx| {
                        // Retain the user's expanded groups and any in-progress field edits.
                        f.form.fields = update.fields;
                        f.form.groups = update.groups;
                        f.form.value = update.value;
                        cx.notify();
                    });
                }
                self.cards.insert(key, card);
                continue;
            }
            let form_width = (self.width - 24.).max(176.);
            let form = cx.new(|_| {
                let form =
                    StitchPropertyForm::new(self.kit.clone(), make_form(component), form_width);
                if matches!(component, Part::Linked(link) if link.kind == LinkKind::Brain) {
                    brain::with_actions(form, self.kit.clone())
                } else {
                    form
                }
            });
            let subscription = cx.subscribe(&form, |this, form, event: &PropertyEvent, cx| {
                let Some(actor) = &mut this.selected else {
                    return;
                };
                let controller = actor.has(Kind::Controller);
                let Some(component) = actor.physics.iter_mut().find(|part| {
                    this.cards
                        .get(part.key())
                        .is_some_and(|card| card.form == form)
                }) else {
                    return;
                };
                let PropertyEvent::Changed(after) = event;
                let Some(next) = component.edited(&form.read(cx).form.value, after) else {
                    return;
                };
                // Enter resets the field from form.value on the next paint.
                // Publish the edit before that paint so a subsequent blur cannot
                // send the old value while the backend patch is in flight.
                *component = next;
                let updated =
                    component.inspector_form(this.three_d, &actor.layer_names, controller);
                form.update(cx, |view, cx| {
                    view.form.fields = updated.fields;
                    view.form.groups = updated.groups;
                    view.form.value = updated.value;
                    cx.notify();
                });
                cx.emit(component.save(&actor.id));
                cx.notify();
            });
            if old.is_some() && reveal.is_none() {
                reveal = Some(format!("physics-{key}"));
            }
            self.cards.insert(
                key,
                Card {
                    form,
                    expanded: old.is_some(),
                    layers_open: false,
                    _subscription: subscription,
                },
            );
        }
        if let Some(target) = reveal {
            self.reveal_section(&target);
        }
    }

    pub(super) fn open_physics(&mut self, key: &str) {
        if let Some(card) = self.cards.get_mut(key) {
            card.expanded = true;
            self.reveal_section(&format!("physics-{key}"));
        }
    }

    pub(super) fn physics_controls(
        &self,
        mut body: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(actor) = &self.selected else {
            return body;
        };
        let kit = &self.kit;

        let mut count = 0;
        let mut constraints = 0;
        for component in &actor.physics {
            let key = component.key().to_owned();
            let Some(card) = self.cards.get(&key) else {
                continue;
            };
            let label = match component {
                Part::Player(kind, _) => kind.label().into(),
                Part::Linked(link) => {
                    if link.kind == LinkKind::Constraint {
                        constraints += 1;
                    }
                    link.label(constraints)
                }
                Part::Rigidbody(_) => "Rigidbody".to_owned(),
                Part::Body(_) => "Physics body".to_owned(),
                Part::Collider(c) => {
                    count += 1;
                    let name = c["name"].as_str().unwrap_or_default().trim();
                    if name.is_empty() {
                        format!("Collider {count}")
                    } else {
                        format!("Collider: {name}")
                    }
                }
            };
            let needs_motor_removal =
                matches!(component, Part::Player(Kind::Controller, _)) && actor.has(Kind::Motor);
            let remove = component.remove(&actor.id);
            let glyph = match component {
                Part::Linked(_) => "link",
                Part::Player(Kind::Camera | Kind::PlayerCamera, _) => "camera",
                Part::Player(..) => "user",
                _ => "box",
            };
            let header = div()
                .flex_none()
                .flex()
                .items_center()
                .bg(kit.c("panelRaised"))
                .child(
                    self.section(
                        &format!("physics-{key}"),
                        label.clone(),
                        glyph,
                        card.expanded,
                    )
                    .flex_1()
                    .min_w_0()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(card) = this.cards.get_mut(&key) {
                            card.expanded = !card.expanded;
                            if card.expanded {
                                this.reveal_section(&format!("physics-{key}"));
                            }
                            cx.notify();
                        }
                    })),
                )
                .when(
                    card.expanded && self.components.is_some() && !needs_motor_removal,
                    |row| {
                        row.child(
                            crate::workspace::tool(
                                kit,
                                "Remove component",
                                "trash-2",
                                false,
                                false,
                            )
                            .id(SharedString::from(format!("remove-{}", component.key())))
                            .aria_label(format!("Remove {label}"))
                            .tab_index(0)
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(remove.clone()))),
                        )
                    },
                );
            body = body.child(header);
            if !card.expanded {
                continue;
            }
            let help = match component {
                Part::Player(Kind::Controller, _) if needs_motor_removal => {
                    "The capsule bumps into walls and floors. Remove the character motor first to remove this controller."
                }
                Part::Player(Kind::Controller, _) => {
                    "The capsule is the shape that bumps into walls and floors."
                }
                Part::Player(Kind::Motor, m) if m["owner"] == "Script" => {
                    "Use motor blocks to steer, jump or stop this character."
                }
                Part::Player(Kind::Motor, m) if m["top_down"] == true => {
                    "Top-down movement uses both axes. Turn it off to use gravity and jumping."
                }
                Part::Player(Kind::Motor, _) => {
                    "Choose Script to use motor blocks. Set Max jumps to 2 for a double jump."
                }
                Part::Player(kind, _) => super::components::purpose(kind.tag()),
                Part::Rigidbody(_) if actor.has(Kind::Controller) => {
                    "The character controller moves this actor. Remove it to use a Dynamic body."
                }
                Part::Body(_) | Part::Rigidbody(_) => {
                    "Static stays put. Dynamic reacts to gravity. Kinematic follows your movement blocks."
                }
                Part::Collider(_) => {
                    "This shape detects contact. Use a trigger to sense overlaps without blocking movement."
                }
                _ => "",
            };
            if !help.is_empty() {
                body = body.child(div().flex_none().text_color(kit.c("textDim")).child(help));
            }
            body = body.child(div().flex_none().child(card.form.clone()));
            if let Some(mask) = component.mask() {
                body = body.child(self.layer_picker(
                    component.key(),
                    &actor.layer_names,
                    mask,
                    card.layers_open,
                    cx,
                ));
            }
            if let Part::Linked(link) = component {
                body = body.child(
                    div()
                        .flex_none()
                        .text_color(kit.c("textDim"))
                        .child(link.hint()),
                );
            }
            if let Part::Collider(c) = component {
                let kind = c["geometry"]["shape"]["kind"].as_str();
                if matches!(
                    kind,
                    None | Some("Box" | "Rect" | "Circle" | "Sphere" | "Capsule" | "Capsule2d")
                ) {
                    let label = if kind.is_none() {
                        "Make independent"
                    } else {
                        "Fit to look"
                    };
                    body = body.child(action(
                        kit,
                        label,
                        ("fit_collider_to_look", json!({"colliderId":c["id"]})),
                        cx,
                    ));
                }
            }
            if matches!(component, Part::Body(_)) {
                body = body
                    .child(div().flex_none().text_color(kit.c("textDim")).child(
                        "Upgrade this actor to edit its Rigidbody and colliders separately.",
                    ))
                    .child(action(
                        kit,
                        "Upgrade physics",
                        ("migrate_physics", json!({"actorId":actor.id})),
                        cx,
                    ));
            }
        }
        body
    }

    pub(super) fn additions(&self) -> Vec<(&'static str, Command)> {
        let Some(actor) = &self.selected else {
            return vec![];
        };
        additions(&actor.id, self.three_d, &actor.physics)
    }
}

fn additions(id: &str, three: bool, parts: &[Part]) -> Vec<(&'static str, Command)> {
    let mut choices = vec![];
    if !parts.iter().any(|p| matches!(p, Part::Body(_))) {
        if parts.iter().any(|p| matches!(p, Part::Rigidbody(_))) {
            choices.push(("Constraint", LinkKind::Constraint.add(id, three)));
        } else {
            let mut command = add(id, three, false);
            if parts
                .iter()
                .any(|p| matches!(p, Part::Player(Kind::Controller, _)))
            {
                command.1["rigidbody"]["body_type"] = "Kinematic".into();
            }
            choices.push(("Rigidbody", command));
        }
        choices.push(("Collider", add(id, three, true)));
        if three && parts.is_empty() {
            let ground = Part::Body(json!({"body":"Static"}));
            choices.push(("Static body", ground.save(id)));
        }
    }
    for (kind, label) in [(LinkKind::Joint, "Joint"), (LinkKind::Brain, "Brain")] {
        if !parts
            .iter()
            .any(|p| matches!(p,Part::Linked(link) if link.kind == kind))
        {
            choices.push((label, kind.add(id, three)));
        }
    }
    choices
}

fn action(
    kit: &Rc<Kit>,
    label: &'static str,
    command: Command,
    cx: &Context<Inspector>,
) -> Stateful<Div> {
    let key = command.1["colliderId"].as_str().unwrap_or_default();
    div()
        .id(SharedString::from(format!("{label}-{key}")))
        .flex_none()
        .child(
            crate::frame::button(kit, label, false)
                .h(px(28.))
                .text_size(px(12.))
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(command.clone()))),
        )
}

#[cfg(test)]
mod tests {
    use super::{Command, Part, geometry};
    use blockloom_core::physics::{ColliderGeometry, ColliderSpec, RigidbodySpec};
    use serde_json::{Value, json};

    fn edit(part: &Part, three_d: bool, path: &str, value: Value) -> Command {
        let form = part.form(three_d);
        let mut changed = form.value.clone();
        assert!(changed.get(path).is_some(), "{path} must be visible");
        changed[path] = value;
        part.command("actor", &form.value, &changed).unwrap()
    }

    #[test]
    fn choices_preserve_legacy_and_repeatable_physics_rules() {
        let labels = |parts: &[Part]| {
            super::additions("a", true, parts)
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(&[]),
            ["Rigidbody", "Collider", "Static body", "Joint", "Brain"]
        );
        let (_, (_, command)) = &super::additions("a", true, &[])[2];
        let body: blockloom_core::components::ActorComponent =
            serde_json::from_value(command["component"].clone()).unwrap();
        assert_eq!(body.name(), "Body");
        assert!(!labels(&[Part::Collider(json!({}))]).contains(&"Static body"));
        let controller = Part::Player(super::Kind::Controller, json!({}));
        let with_controller = super::additions("a", true, &[controller]);
        assert_eq!(
            with_controller[0].1.1["rigidbody"]["body_type"],
            "Kinematic"
        );
        assert_eq!(labels(&[Part::Body(json!({}))]), ["Joint", "Brain"]);
        assert_eq!(
            labels(&[Part::Rigidbody(json!({})), Part::Collider(json!({}))]),
            ["Constraint", "Collider", "Joint", "Brain"]
        );
    }

    #[test]
    fn body_controls_follow_mode_and_keep_unedited_precision() {
        let mut spec = json!(RigidbodySpec::default());
        spec["gravity_scale"] = json!(1.2345678);
        let part = Part::Rigidbody(spec);
        let two = part.form(false);
        assert!(two.value.get("/constraints/freeze_position/2").is_none());
        assert!(two.value.get("/constraints/freeze_rotation/0").is_none());
        assert!(
            part.form(true)
                .value
                .get("/constraints/freeze_position/2")
                .is_some()
        );
        let mut blur = two.value.clone();
        blur["gravity_scale"] = json!(1.234568);
        assert!(part.command("actor", &two.value, &blur).is_none());

        let (_, args) = edit(&part, false, "use_gravity", false.into());
        assert_eq!(args["rigidbody"]["gravity_scale"], 1.2345678);
        let part = Part::Rigidbody(args["rigidbody"].clone());
        assert!(part.form(false).value.get("gravity_scale").is_none());
        let (_, args) = edit(&part, false, "mass_mode", "Density".into());
        let part = Part::Rigidbody(args["rigidbody"].clone());
        assert_eq!(part.form(false).value["/mass/density"], 1);
        let (_, args) = edit(&part, false, "custom_center", true.into());
        let body: RigidbodySpec = serde_json::from_value(args["rigidbody"].clone()).unwrap();
        assert_eq!(body.center_of_mass, Some([0.; 3]));
        assert_eq!(body.inertia, Some([1.; 3]));
    }

    #[test]
    fn collider_changes_preserve_asset_masks_and_hidden_axis() {
        let part = Part::Collider(json!({
            "id":"sensor", "center":[1,2,3], "rotation":[5,6,7],
            "geometry":{"kind":"FromLook"}, "one_way":true, "trigger":false,
            "material":{"kind":"Asset","id":"wood"}, "legacy_mask":31
        }));
        let (_, args) = edit(&part, false, "trigger", true.into());
        let c = &args["collider"];
        assert_eq!(c["one_way"], false);
        assert_eq!(c["trigger"], true);
        let (_, args) = edit(&Part::Collider(c.clone()), false, "/center/1", json!(10));
        let c = &args["collider"];
        assert_eq!(c["center"], json!([1, 10, 3]));
        assert_eq!(c["material"]["id"], "wood");
        assert_eq!(c["legacy_mask"], 31);
        let part = Part::Collider(c.clone());
        assert!(part.form(false).value.get("friction").is_none());
        assert!(part.form(false).value.get("bounce").is_none());
        let (_, args) = edit(&part, true, "friction", json!(0.2));
        let saved: ColliderSpec = serde_json::from_value(args["collider"].clone()).unwrap();
        assert_eq!(saved.material_overrides.dynamic_friction, Some(0.2));
        assert_eq!(saved.material_overrides.static_friction, Some(0.2));
    }

    #[test]
    fn shape_presets_match_the_saved_schema() {
        for label in [
            "Follows look",
            "Rectangle",
            "Circle",
            "Capsule 2D",
            "Edge",
            "Box",
            "Sphere",
            "Capsule",
        ] {
            let _: ColliderGeometry = serde_json::from_value(geometry(label).unwrap()).unwrap();
        }
        assert!(geometry("Mesh").is_none());
    }

    #[test]
    fn legacy_body_edits_use_the_existing_component_until_upgrade() {
        let body = Part::Body(json!({"body":"Static","friction":0.2,"collision_mask":5}));
        let (command, args) = edit(&body, false, "friction", json!(0.6));
        assert_eq!(command, "set_actor_component");
        assert_eq!(args["name"], "Body");
        assert_eq!(args["component"]["physics"]["friction"], 0.6);
        assert_eq!(args["component"]["physics"]["collision_mask"], 5);
        assert!(body.form(true).value.get("one_way").is_none());
    }
}
