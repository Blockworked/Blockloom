//! Actor references show names in the inspector, but edits always store IDs.
use super::{Command, Part, Rows, brain};
use blockloom_core::{ai::BehaviorNode, physics::ConstraintKind, scene::Mode};
use serde_json::{Value, json};
use std::{collections::HashSet, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::sidebar::inspector) enum LinkKind {
    Constraint,
    Joint,
    Brain,
}

impl LinkKind {
    fn tag(self) -> &'static str {
        match self {
            Self::Constraint => "Constraint",
            Self::Joint => "Joint",
            Self::Brain => "Brain",
        }
    }

    fn field(self) -> &'static str {
        match self {
            Self::Constraint => "constraint",
            Self::Joint => "joint",
            Self::Brain => "brain",
        }
    }

    pub(in crate::sidebar::inspector) fn add(self, actor: &str, three_d: bool) -> Command {
        if self != Self::Constraint {
            return ("add_component", json!({"actorId":actor,"type":self.tag()}));
        }
        let mode = if three_d { Mode::ThreeD } else { Mode::TwoD };
        let axis = ConstraintKind::Hinge.default_axis(mode);
        (
            "add_constraint",
            json!({"actorId":actor,"constraint":{
                "kind":"Hinge","axis":axis,"connected_axis":axis
            }}),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Target {
    id: String,
    name: String,
    label: String,
    rigidbody: bool,
}

fn targets(actors: &[Value], owner: &str) -> Vec<Target> {
    let mut used = HashSet::from([
        "The world".to_owned(),
        "Choose actor".to_owned(),
        "Unavailable".to_owned(),
    ]);
    actors
        .iter()
        .filter_map(|a| {
            let id = a["id"].as_str()?;
            if id == owner {
                return None;
            }
            let name = a["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id);
            let mut label = name.to_owned();
            let mut n = 1;
            while !used.insert(label.clone()) {
                n += 1;
                label = format!("{name} ({n})");
            }
            let rigidbody = a["components"]
                .as_array()
                .is_some_and(|components| components.iter().any(|c| c["component"] == "Rigidbody"));
            Some(Target {
                id: id.into(),
                name: name.into(),
                label,
                rigidbody,
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(in crate::sidebar::inspector) struct Linked {
    pub(super) kind: LinkKind,
    pub(super) key: String,
    spec: Value,
    targets: Rc<Vec<Target>>,
}

pub(in crate::sidebar::inspector) fn parts(
    components: &[Value],
    actors: &[Value],
    owner: &str,
) -> Vec<Part> {
    // Only collect names when this actor has a target picker, once for all its joints.
    let mut names = None;
    components
        .iter()
        .filter_map(|component| {
            let kind = match component["component"].as_str()? {
                "Constraint" => LinkKind::Constraint,
                "Joint" => LinkKind::Joint,
                "Brain" => LinkKind::Brain,
                _ => return Part::read(component),
            };
            let spec = &component[kind.field()];
            let key = if kind == LinkKind::Constraint {
                format!("Constraint-{}", spec["id"].as_str()?)
            } else {
                kind.tag().to_owned()
            };
            let targets = names
                .get_or_insert_with(|| Rc::new(targets(actors, owner)))
                .clone();
            Some(Part::Linked(Linked {
                kind,
                key,
                spec: spec.clone(),
                targets,
            }))
        })
        .collect()
}

/// Which actor of the target's name a Brain goes for.
const PICKS: [(&str, &str); 2] = [
    ("Named", "That actor"),
    ("NearestVisible", "Nearest one in sight"),
];

impl Linked {
    pub(super) fn label(&self, index: usize) -> String {
        if self.kind == LinkKind::Constraint {
            let name = self.spec["name"].as_str().unwrap_or_default().trim();
            return if name.is_empty() {
                format!("Constraint {index}")
            } else {
                format!("Constraint: {name}")
            };
        }
        self.kind.tag().into()
    }

    pub(super) fn hint(&self) -> &'static str {
        match self.kind {
            LinkKind::Constraint => {
                "Only actors with a Rigidbody appear here. Set break force or torque to 0 to disable that threshold."
            }
            LinkKind::Joint => "For separate motors and limits, add a constraint to a Rigidbody.",
            LinkKind::Brain => {
                "A selector stops at the first success. A sequence needs every step to succeed. Go to last seen needs a Sees target step. Remove child steps before changing a branch to an action."
            }
        }
    }

    pub(super) fn remove(&self, actor: &str) -> Command {
        if self.kind == LinkKind::Constraint {
            ("remove_constraint", json!({"constraintId":self.spec["id"]}))
        } else {
            (
                "remove_actor_component",
                json!({"actorId":actor,"name":self.kind.tag()}),
            )
        }
    }

    pub(super) fn save(&self, actor: &str) -> Command {
        if self.kind == LinkKind::Constraint {
            ("set_constraint", json!({"constraint":self.spec}))
        } else {
            let mut component = json!({"component":self.kind.tag()});
            component[self.kind.field()] = self.spec.clone();
            (
                "set_actor_component",
                json!({"actorId":actor,"name":self.kind.tag(),"component":component}),
            )
        }
    }

    fn empty(&self) -> &'static str {
        if self.kind == LinkKind::Constraint {
            "The world"
        } else {
            "Choose actor"
        }
    }

    fn eligible(&self) -> impl Iterator<Item = &Target> {
        self.targets
            .iter()
            .filter(|t| self.kind != LinkKind::Constraint || t.rigidbody)
    }

    fn picker(&self, rows: &mut Rows) {
        let current = self.spec["target"].as_str().unwrap_or_default();
        let mut options = vec![self.empty()];
        options.extend(self.eligible().map(|t| t.label.as_str()));
        let display = if current.is_empty() {
            self.empty()
        } else {
            self.eligible()
                .find(|t| t.id == current)
                .or_else(|| {
                    self.eligible()
                        .find(|t| self.kind == LinkKind::Brain && t.name == current)
                })
                .map(|t| t.label.as_str())
                .unwrap_or_else(|| {
                    options.push("Unavailable");
                    "Unavailable"
                })
        };
        rows.choice("target", "Connect to", &json!(display), &options);
    }

    pub(super) fn rows(&self, rows: &mut Rows, three_d: bool) {
        let s = &self.spec;
        if self.kind == LinkKind::Constraint {
            rows.field("name", "Name", &s["name"], "string");
            rows.field("enabled", "Enabled", &s["enabled"], "bool");
        }
        self.picker(rows);
        if self.kind == LinkKind::Brain {
            let picks = PICKS.map(|(_, label)| label);
            let pick = PICKS.iter().find(|(kind, _)| s["pick"] == *kind);
            rows.choice(
                "pick",
                "Go for",
                &json!(pick.map_or(picks[0], |(_, label)| label)),
                &picks,
            );
            for (key, label) in [
                ("speed", "Speed"),
                ("sight", "Sight"),
                ("fov", "View angle"),
                ("memory", "Remember for"),
                ("separation", "Separation"),
            ] {
                rows.number(key, label, &s[key], Some(0.));
            }
            let layer = rows.field("layer", "Layer mask", &s["layer"], "int");
            layer["min"] = 0.into();
            layer["max"] = u32::MAX.into();
            brain::rows(rows, &s["tree"]);
            return;
        }
        let axes: &[usize] = if three_d { &[0, 1, 2] } else { &[0, 1] };
        if self.kind == LinkKind::Joint {
            rows.choice("kind", "Kind", &s["kind"], &["Fixed", "Hinge", "Rope"]);
            rows.axes("/anchor", "Anchor", &s["anchor"], axes, None);
            if s["kind"] == "Rope" {
                rows.number("length", "Rope length", &s["length"], Some(0.));
            }
            return;
        }

        let mode = if three_d { Mode::ThreeD } else { Mode::TwoD };
        let kinds = ConstraintKind::ALL
            .into_iter()
            .filter(|k| k.in_mode(mode))
            .collect::<Vec<_>>();
        rows.field("kind", "Kind", &s["kind"], "choice")["options"] = json!(kinds);
        rows.axes("/anchor", "Anchor", &s["anchor"], axes, None);
        rows.field(
            "auto_configure",
            "Auto anchor",
            &s["auto_configure"],
            "bool",
        );
        if s["auto_configure"] == false {
            let label = if s["target"] == "" { "World" } else { "Other" };
            rows.axes(
                "/connected_anchor",
                label,
                &s["connected_anchor"],
                axes,
                None,
            );
        }
        let kind = s["kind"].as_str().unwrap_or_default();
        let turns = matches!(kind, "Ball" | "Hinge");
        let motor = matches!(kind, "Hinge" | "Slider" | "Wheel");
        if three_d && motor {
            rows.axes("/axis", "Axis", &s["axis"], axes, None);
        }
        if motor || turns {
            let label = if turns { "Limit angle" } else { "Limit travel" };
            rows.field("/limit/enabled", label, &s["limit"]["enabled"], "bool");
            if s["limit"]["enabled"] == true {
                range(rows, s, "/limit/min", "/limit/max", turns);
            }
        }
        if motor {
            let m = &s["motor"];
            rows.choice(
                "/motor/mode",
                "Motor",
                &m["mode"],
                &["Off", "Velocity", "Position"],
            );
            if m["mode"] != "Off" {
                let label = if m["mode"] == "Velocity" {
                    "Speed"
                } else {
                    "Target"
                };
                rows.number("/motor/target", label, &m["target"], None);
                rows.number("/motor/max_force", "Max force", &m["max_force"], Some(0.));
                if m["mode"] == "Position" {
                    rows.number(
                        "/motor/stiffness",
                        "Motor spring",
                        &m["stiffness"],
                        Some(0.),
                    );
                }
                rows.number("/motor/damping", "Motor drag", &m["damping"], Some(0.));
            }
        }
        if matches!(kind, "Spring" | "Wheel") {
            let spring = &s["spring"];
            rows.number(
                "/spring/stiffness",
                "Stiffness",
                &spring["stiffness"],
                Some(0.),
            );
            rows.number("/spring/damping", "Damping", &spring["damping"], Some(0.));
            if kind == "Spring" {
                rows.number(
                    "/spring/rest_length",
                    "Rest length",
                    &spring["rest_length"],
                    Some(0.),
                );
            }
        }
        if kind == "Distance" {
            rows.number("min_distance", "Min distance", &s["min_distance"], Some(0.));
            rows.fields.last_mut().unwrap()["max"] = s["max_distance"].clone();
            rows.number(
                "max_distance",
                "Max distance",
                &s["max_distance"],
                Some(0.01f32.max(s["min_distance"].as_f64().unwrap_or_default() as f32)),
            );
        }
        if kind == "Configurable" {
            for (i, label) in ["Move X", "Move Y", "Move Z", "Turn X", "Turn Y", "Turn Z"]
                .into_iter()
                .enumerate()
            {
                if !three_d && !matches!(i, 0 | 1 | 5) {
                    continue;
                }
                rows.choice(
                    &format!("/axes/{i}"),
                    label,
                    &s["axes"][i],
                    &["Locked", "Limited", "Free"],
                );
                if s["axes"][i] == "Limited" {
                    range(
                        rows,
                        s,
                        &format!("/axis_limits/{i}/0"),
                        &format!("/axis_limits/{i}/1"),
                        i >= 3,
                    );
                }
            }
        }
        for (key, label) in [
            ("break_force", "Break force"),
            ("break_torque", "Break torque"),
        ] {
            let threshold = s[key].as_f64().unwrap_or_default();
            rows.number(key, label, &json!(threshold), Some(0.));
        }
        if !s["break_force"].is_null() || !s["break_torque"].is_null() {
            rows.field("break_message", "On break", &s["break_message"], "string");
        }
        rows.field(
            "enable_collision",
            "Collide",
            &s["enable_collision"],
            "bool",
        );
    }

    pub(super) fn edited(&self, key: &str, value: &Value) -> Option<Self> {
        let mut next = self.clone();
        let s = &mut next.spec;
        match key {
            "target" => {
                let label = value.as_str()?;
                let target = if label == self.empty() {
                    ""
                } else {
                    self.eligible().find(|t| t.label == label)?.id.as_str()
                };
                s[key] = target.into();
            }
            "pick" => s[key] = PICKS.iter().find(|(_, label)| value == *label)?.0.into(),
            path if self.kind == LinkKind::Brain && path.starts_with("/tree/") => {
                brain::edit(s, path, value)?;
            }
            "tree" => {
                serde_json::from_value::<BehaviorNode>(value.clone()).ok()?;
                s[key] = value.clone();
            }
            "kind" if self.kind == LinkKind::Constraint => {
                let kind = value.as_str()?;
                if !matches!(kind, "Hinge" | "Slider" | "Wheel") {
                    s["motor"]["mode"] = "Off".into();
                }
                if matches!(kind, "Hinge" | "Ball") {
                    for bound in ["min", "max"] {
                        let v = s["limit"][bound].as_f64()?;
                        if v.abs() > 180. {
                            s["limit"][bound] = v.clamp(-180., 180.).into();
                        }
                    }
                } else if !matches!(kind, "Slider" | "Wheel") {
                    s["limit"]["enabled"] = false.into();
                }
                s[key] = value.clone();
            }
            "break_force" | "break_torque" if value.as_f64()? <= 0. => s[key] = Value::Null,
            path if path.starts_with('/') => {
                *s.pointer_mut(path)? = value.clone();
                if path.starts_with("/axis/") {
                    // The backend rejects zero length axes, including during a direction change.
                    if s["axis"]
                        .as_array()?
                        .iter()
                        .all(|v| v.as_f64().unwrap_or_default().abs() < 0.0001)
                    {
                        return None;
                    }
                    s["connected_axis"] = s["axis"].clone();
                }
            }
            _ => s[key] = value.clone(),
        }
        (next != *self).then_some(next)
    }
}

fn range(rows: &mut Rows, spec: &Value, low: &str, high: &str, angle: bool) {
    let min = spec.pointer(low).unwrap_or(&Value::Null);
    let max = spec.pointer(high).unwrap_or(&Value::Null);
    let lower = rows.field(
        low,
        if angle { "Min degrees" } else { "Minimum" },
        min,
        "number",
    );
    lower["max"] = max.clone();
    if angle {
        lower["min"] = (-180).into();
    }
    let upper = rows.field(
        high,
        if angle { "Max degrees" } else { "Maximum" },
        max,
        "number",
    );
    upper["min"] = min.clone();
    if angle {
        upper["max"] = 180.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::{physics::ConstraintSpec, registry};

    fn link(kind: ConstraintKind) -> Part {
        let actors = [
            json!({"id":"owner","name":"Self","components":[{"component":"Rigidbody"}]}),
            json!({"id":"a","name":"Door","components":[{"component":"Rigidbody"}]}),
            json!({"id":"b","name":"Door","components":[{"component":"Rigidbody"}]}),
            json!({"id":"c","name":"Cloud","components":[]}),
        ];
        let mut spec = ConstraintSpec::of(kind, Mode::ThreeD);
        spec.anchor[2] = 99.0;
        let constraint = json!({"component":"Constraint","constraint":spec});
        parts(&[constraint], &actors, "owner").pop().unwrap()
    }

    fn edit(part: &Part, key: &str, value: Value) -> Part {
        let original = part.form(true).value;
        assert!(original.get(key).is_some());
        let mut after = original.clone();
        after[key] = value;
        part.edited(&original, &after).unwrap()
    }

    #[test]
    fn target_labels_disambiguate_bodies_and_write_ids() {
        let part = link(ConstraintKind::Hinge);
        let form = part.form(false);
        let options =
            |key: &str| &form.fields.iter().find(|f| f["name"] == key).unwrap()["options"];
        assert_eq!(options("target"), &json!(["The world", "Door", "Door (2)"]));
        assert!(!options("kind").as_array().unwrap().contains(&json!("Ball")));
        assert!(form.value.get("/anchor/2").is_none());
        let part = edit(&part, "target", json!("Door (2)"));
        let (cmd, args) = part.save("owner");
        assert_eq!(cmd, "set_constraint");
        assert_eq!(args["constraint"]["target"], "b");
        assert_eq!(args["constraint"]["anchor"][2], 99.0);
        assert_eq!(
            edit(&part, "target", json!("The world")).save("owner").1["constraint"]["target"],
            ""
        );
    }

    #[test]
    fn motor_axis_and_breaking_edits_remain_valid_across_kind_changes() {
        let part = link(ConstraintKind::Hinge);
        let part = edit(&part, "/axis/0", json!(1));
        let part = edit(&part, "/motor/mode", json!("Position"));
        let part = edit(&part, "/motor/target", json!(45));
        let part = edit(&part, "break_force", json!(40));
        let part = edit(&part, "break_message", json!("detached"));
        let part = edit(&part, "kind", json!("Spring"));
        let part = edit(&part, "/spring/rest_length", json!(3));
        let spec: ConstraintSpec =
            serde_json::from_value(part.save("owner").1["constraint"].clone()).unwrap();
        assert_eq!(spec.axis, spec.connected_axis);
        assert_eq!(spec.motor.target, 45.);
        assert_eq!(spec.spring.rest_length, 3.);
        assert!(spec.validate(Mode::ThreeD).is_empty());
        assert_eq!(spec.break_message, "detached");
        assert!(
            edit(&part, "break_force", json!(0)).save("owner").1["constraint"]["break_force"]
                .is_null()
        );
    }

    #[test]
    fn planar_configurable_constraint_uses_the_z_turn() {
        let part = link(ConstraintKind::Configurable);
        let part = edit(&part, "/axes/5", json!("Limited"));
        let flat = part.form(false).value;
        for i in 0..6 {
            assert_eq!(
                flat.get(format!("/axes/{i}")).is_some(),
                matches!(i, 0 | 1 | 5)
            );
        }
        assert!(flat.get("/axis_limits/5/1").is_some());
        assert!(flat.get("/axis_limits/5/0").is_some());
    }

    #[test]
    fn legacy_joint_and_brain_keep_their_typed_components() {
        let components = ["Joint", "Brain"]
            .map(|tag| json!(registry::default_component(tag, Mode::TwoD).unwrap()));
        let parts = parts(&components, &[], "owner");
        let rope = edit(&parts[0], "kind", json!("Rope"));
        let rope = edit(&rope, "length", json!(7));
        assert_eq!(rope.save("owner").1["component"]["joint"]["length"], 7);
        let brain = edit(&parts[1], "tree", json!({"node":"Idle"}));
        assert_eq!(
            brain.save("owner").1["component"]["brain"]["tree"]["node"],
            "Idle"
        );
        let before = brain.form(false).value;
        let mut after = before.clone();
        after["tree"] = json!({"node":"Invalid"});
        assert!(brain.edited(&before, &after).is_none());
    }
}
