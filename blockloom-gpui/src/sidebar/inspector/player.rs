//! Preview the complete transaction before changing an actor's physics or camera.
//! Only an open setup card owns controls or requests data from the worker.
mod components;
use super::{
    Command, Control, ControlEvent, Field, Inspector, Selection, StitchControl, icon, physics::Part,
};
use blockloom_core::physics::presets::{PlayerPreset, PlayerProfile};
use blockstitch_view::controls::{Check, Combo};
pub(super) use components::Kind;
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, PartialEq)]
enum Choice {
    Preset(PlayerPreset),
    Profile(String),
}

fn choices(three_d: bool, profiles: &Value) -> Vec<Choice> {
    let mode = if three_d { "ThreeD" } else { "TwoD" };
    PlayerPreset::ALL
        .into_iter()
        .filter(|p| p.mode().is_3d() == three_d)
        .map(Choice::Preset)
        .chain(
            profiles
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| {
                    p["valid"] == true
                        && p["mode"] == mode
                        && p["version"]
                            .as_u64()
                            .is_none_or(|v| v <= u64::from(PlayerProfile::VERSION))
                })
                .filter_map(|p| p["name"].as_str().map(|name| Choice::Profile(name.into()))),
        )
        .collect()
}

impl Choice {
    fn label(&self) -> String {
        match self {
            Self::Preset(p) => p.label().into(),
            Self::Profile(name) => format!("Profile: {name}"),
        }
    }

    fn apply(&self, actor: &str, preview: &Value, convert: bool) -> Option<Command> {
        if preview["actor"] != actor
            || !preview["blocked"].is_null()
            || !preview["steps"].is_array()
        {
            return None;
        }
        let conflicts = !preview["conflicts"].as_array()?.is_empty();
        if conflicts && !convert {
            return None;
        }
        let convert = conflicts && convert;
        Some(match self {
            Self::Preset(p) if preview["preset"] == json!(p) => (
                "apply_player_preset",
                json!({"actorId":actor,"preset":p.name(),"convert":convert}),
            ),
            Self::Preset(_) => return None,
            Self::Profile(name) => (
                "apply_player_profile",
                json!({"actorId":actor,"name":name,"convert":convert}),
            ),
        })
    }
}

fn profile_name(name: &str, profiles: &Value) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_'))
    {
        return Err("Use letters, numbers, spaces, dashes or underscores.".into());
    }
    let entries = profiles
        .as_array()
        .ok_or("Could not check existing profiles.")?;
    let key = name.to_lowercase();
    if entries
        .iter()
        .any(|p| p["name"].as_str().is_some_and(|n| n.to_lowercase() == key))
    {
        return Err("That profile already exists. Choose another name.".into());
    }
    Ok(name.into())
}

// A token is unique across all inspector instances. Dropping the setup card
// invalidates every outstanding reply for a scene or actor that was closed.
fn request((cmd, args): Command, cx: &mut Context<Inspector>) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    cx.emit(("_gpui_player", json!({"token":token,"cmd":cmd,"args":args})));
    token
}

enum Operation {
    Apply,
    CheckName(String),
    Save(String),
}

pub(super) struct Setup {
    actor: String,
    choices: Vec<Choice>,
    index: usize,
    picker: Entity<StitchControl>,
    conversion: Entity<StitchControl>,
    name: Entity<StitchControl>,
    preview: Value,
    preview_token: Option<u64>,
    list_token: Option<u64>,
    pending: Option<(u64, Operation)>,
    message: Result<String, String>,
}

impl Setup {
    pub(super) fn set_width(&self, width: f64, cx: &mut Context<Inspector>) {
        for control in [&self.picker, &self.conversion, &self.name] {
            control.update(cx, |view, cx| {
                view.size = Some((width, 30.));
                cx.notify();
            });
        }
    }

    fn new(
        inspector: &Inspector,
        actor: String,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Self {
        let choices = choices(inspector.three_d, &Value::Null);
        let control_width = (inspector.width - 24.).max(176.);
        let mut make = |spec, name: &str| {
            cx.new(|cx| {
                let mut view = StitchControl::new(spec, inspector.kit.clone(), window, cx);
                view.set_accessible_name(Some(name.into()), cx);
                view.size = Some((control_width, 30.));
                view
            })
        };
        let picker = make(
            Control::Combo(Combo {
                enabled: true,
                model: choices.iter().map(Choice::label).collect(),
                current_index: 0,
                ..Default::default()
            }),
            "Player preset or profile",
        );
        let conversion = make(
            Control::Check(Check {
                enabled: true,
                text: "Convert physics".into(),
                ..Default::default()
            }),
            "Convert physics",
        );
        let name = make(
            Control::Field(Field {
                enabled: true,
                placeholder_text: "New profile name".into(),
                ..Default::default()
            }),
            "New profile name",
        );
        cx.subscribe(&picker, |this, source, event: &ControlEvent, cx| {
            if let Some(setup) = &mut this.setup
                && source == setup.picker
                && let ControlEvent::Selected(i) = event
                && *i < setup.choices.len()
                && setup.index != *i
            {
                setup.index = *i;
                setup.message = Ok(String::new());
                setup.preview(cx);
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&conversion, |_, _, _: &ControlEvent, cx| cx.notify())
            .detach();
        cx.subscribe(&name, |this, source, event: &ControlEvent, cx| {
            if let Some(setup) = &mut this.setup
                && setup.name == source
                && matches!(event, ControlEvent::Accepted)
            {
                setup.save(cx);
            }
        })
        .detach();
        let mut setup = Self {
            actor,
            choices,
            index: 0,
            picker,
            conversion,
            name,
            preview: Value::Null,
            preview_token: None,
            list_token: None,
            pending: None,
            message: Ok(String::new()),
        };
        setup.preview(cx);
        setup.list_token = Some(request(("list_player_profiles", json!({})), cx));
        setup
    }

    fn preview(&mut self, cx: &mut Context<Inspector>) {
        self.preview = Value::Null;
        self.conversion.update(cx, |field, cx| {
            if let Control::Check(check) = &mut field.control {
                check.checked = false;
            }
            cx.notify();
        });
        // A saved profile has no preview endpoint. It uses the same conflict
        // checks as a preset of this dimension. Never show preset steps for it.
        let preset = match &self.choices[self.index] {
            Choice::Preset(p) => *p,
            Choice::Profile(_) => match self.choices[0] {
                Choice::Preset(p) => p,
                _ => unreachable!(),
            },
        };
        self.preview_token = Some(request(
            (
                "preview_player_preset",
                json!({"actorId":self.actor,"preset":preset.name()}),
            ),
            cx,
        ));
    }

    fn save(&mut self, cx: &mut Context<Inspector>) {
        if self.pending.is_some() {
            return;
        }
        let name = self.name.read(cx).text().unwrap_or_default();
        self.message = Ok(String::new());
        self.pending = Some((
            request(("list_player_profiles", json!({})), cx),
            Operation::CheckName(name),
        ));
        cx.notify();
    }

    fn apply(&self, cx: &App) -> Option<Command> {
        if self.pending.is_some() {
            return None;
        }
        let convert =
            matches!(&self.conversion.read(cx).control, Control::Check(check) if check.checked);
        self.choices[self.index].apply(&self.actor, &self.preview, convert)
    }

    fn sync_profiles(
        &mut self,
        three_d: bool,
        profiles: Value,
        select: Choice,
        cx: &mut Context<Inspector>,
    ) {
        self.choices = choices(three_d, &profiles);
        self.index = self.choices.iter().position(|p| *p == select).unwrap_or(0);
        self.picker.update(cx, |control, cx| {
            if let Control::Combo(c) = &mut control.control {
                c.model = self.choices.iter().map(Choice::label).collect();
                c.current_index = self.index;
                cx.notify();
            }
        });
    }

    fn reply(
        &mut self,
        three_d: bool,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Inspector>,
    ) {
        if self.preview_token == Some(token) {
            self.preview_token = None;
            match result {
                Ok(value) => self.preview = value,
                Err(err) => self.message = Err(err),
            }
        } else if self.list_token == Some(token) {
            self.list_token = None;
            match result {
                Ok(items) => {
                    self.sync_profiles(three_d, items, self.choices[self.index].clone(), cx)
                }
                Err(err) => self.message = Err(err),
            }
        } else if self.pending.as_ref().is_some_and(|(id, _)| *id == token) {
            let (_, op) = self.pending.take().unwrap();
            match (op, result) {
                (_, Err(err)) => self.message = Err(err),
                (Operation::Apply, Ok(_)) => {
                    self.message = Ok("Player setup applied.".into());
                    self.preview(cx);
                }
                (Operation::CheckName(raw), Ok(items)) => match profile_name(&raw, &items) {
                    Ok(name) => {
                        let cmd = (
                            "save_player_profile",
                            json!({"actorId":self.actor,"name":name}),
                        );
                        self.pending = Some((request(cmd, cx), Operation::Save(name)));
                    }
                    Err(error) => self.message = Err(error),
                },
                (Operation::Save(name), Ok(_)) => {
                    self.message = Ok(format!("Saved profile {name}."));
                    self.name.update(cx, |field, cx| {
                        if field.text().unwrap_or_default().trim() == name {
                            field.set_text("", cx);
                        }
                    });
                    self.list_token = Some(request(("list_player_profiles", json!({})), cx));
                }
            }
        } else {
            return;
        }
        cx.notify();
    }
}

impl Inspector {
    pub fn player_reply(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(setup) = &mut self.setup {
            setup.reply(self.three_d, token, result, cx);
        }
    }

    pub(super) fn sync_player(&mut self, old: Option<&Selection>, cx: &mut Context<Self>) {
        let Some(setup) = &mut self.setup else { return };
        let Some(actor) = self.selected.as_ref().filter(|a| a.id == setup.actor) else {
            self.setup = None;
            return;
        };
        if setup.pending.is_none() && old.is_none_or(|old| old.physics != actor.physics) {
            setup.preview(cx);
        }
    }
}

fn preview_text(choice: &Choice, preview: &Value) -> String {
    if let Some(reason) = preview["blocked"].as_str() {
        return reason.into();
    }
    if matches!(choice, Choice::Profile(_)) {
        return "Uses the saved controller and any saved motor and camera. A saved camera moves the scene view to this actor.".into();
    }
    let mut lines = Vec::new();
    let steps = preview["steps"].as_array().into_iter().flatten();
    for (kind, verb) in [("Add", "Adds"), ("Replace", "Replaces")] {
        let parts: Vec<_> = steps
            .clone()
            .filter(|s| s["kind"] == kind)
            .filter_map(|s| {
                let name = s["component"].as_str()?;
                Some(match name {
                    "CharacterController" => "controller",
                    "CharacterMotor" => "motor",
                    "PlayerCamera" => "player camera",
                    "Camera" => "camera",
                    "Look" => "a basic shape",
                    "Input" => s["detail"].as_str()?,
                    other => other,
                })
            })
            .collect();
        if !parts.is_empty() {
            lines.push(format!("{verb} {}.", parts.join(", ")));
        }
    }
    if steps
        .clone()
        .any(|s| s["kind"] == "Remove" && s["component"] == "Camera")
    {
        lines.push("Moves the camera from another actor to this one.".into());
    }
    lines.join(" ")
}

impl Selection {
    fn has(&self, kind: Kind) -> bool {
        self.physics
            .iter()
            .any(|c| matches!(c, Part::Player(k, _) if *k == kind))
    }
}

impl Inspector {
    pub(super) fn player_controls(
        &self,
        mut body: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let Some(actor) = &self.selected else {
            return body;
        };
        let kit = &self.kit;
        let hover = kit.c("hover");
        let has_controller = actor.has(Kind::Controller);
        let title = if has_controller {
            "Player setup"
        } else {
            "Make this a player"
        };
        let button = |label, primary| {
            crate::frame::button(kit, label, primary)
                .h(px(29.))
                .text_size(px(12.))
        };
        let hint = |text: String| div().flex_none().text_color(kit.c("textDim")).child(text);
        body = body.child(
            div()
                .flex_none()
                .border_t_1()
                .border_color(kit.c("borderSoft"))
                .pt_1()
                .child(
                    div()
                        .id("player-setup")
                        .role(Role::Button)
                        .aria_label(title)
                        .tab_index(0)
                        .flex()
                        .items_center()
                        .gap_1()
                        .h(px(28.))
                        .cursor_pointer()
                        .rounded(px(5.))
                        .hover(move |s| s.bg(hover))
                        .child(icon(
                            kit,
                            if self.setup.is_some() {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                        ))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.setup.take().is_none()
                                && let Some(actor) = &this.selected
                            {
                                this.setup = Some(Setup::new(this, actor.id.clone(), window, cx));
                            }
                            cx.notify();
                        })),
                ),
        );
        let Some(setup) = &self.setup else {
            return body;
        };
        body = body.child(div().flex_none().child(setup.picker.clone()));
        let choice = &setup.choices[setup.index];
        if setup.preview_token.is_some() {
            body = body.child(hint("Checking this actor…".into()));
        } else if !setup.preview.is_null() {
            body = body.child(hint(preview_text(choice, &setup.preview)));
            if let Some(conflicts) = setup.preview["conflicts"]
                .as_array()
                .filter(|c| !c.is_empty())
            {
                for conflict in conflicts {
                    if let Some(change) = conflict["conversion"].as_str() {
                        body = body.child(hint(format!("If converted, {change}.")));
                    }
                }
                body = body.child(div().flex_none().child(setup.conversion.clone()));
            }
            let label = match choice {
                Choice::Profile(_) => "Apply profile",
                Choice::Preset(_) if has_controller => "Apply preset",
                Choice::Preset(_) => "Make player",
            };
            let enabled = setup.apply(cx).is_some();
            body = body.child(
                button(label, true)
                    .when(!enabled, |d| {
                        d.opacity(0.4).tab_stop(false).cursor_default()
                    })
                    .when(enabled, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            if let Some(setup) = &mut this.setup
                                && let Some(cmd) = setup.apply(cx)
                            {
                                setup.message = Ok(String::new());
                                setup.pending = Some((request(cmd, cx), Operation::Apply));
                                cx.notify();
                            }
                        }))
                    }),
            );
        }
        if has_controller {
            body = body
                .child(div().flex_none().child(setup.name.clone()))
                .child(
                    button("Save profile", false)
                        .when(setup.pending.is_some(), |d| {
                            d.opacity(0.4).tab_stop(false).cursor_default()
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(setup) = &mut this.setup {
                                setup.save(cx);
                            }
                        })),
                );
        }
        match &setup.message {
            Ok(message) if !message.is_empty() => body = body.child(hint(message.clone())),
            Err(error) => {
                body = body.child(
                    div()
                        .flex_none()
                        .text_color(kit.c("danger"))
                        .child(error.clone()),
                )
            }
            _ => {}
        }
        let mut first = true;
        for kind in Kind::ALL {
            if actor.has(kind)
                || kind == Kind::Motor && !has_controller
                || kind == Kind::PlayerCamera && !actor.has(Kind::Camera)
            {
                continue;
            }
            if first {
                body = body.child(
                    div()
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .mt_1()
                        .child("Individual components"),
                );
                first = false;
            }
            if kind == Kind::Camera {
                body = body.child(hint(
                    "Adding a camera moves the scene view to this actor.".into(),
                ));
            }
            let label = match kind {
                Kind::Controller => "Add controller",
                Kind::Motor => "Add motor",
                Kind::Camera => "Add camera",
                Kind::PlayerCamera => "Add player camera",
            };
            body = body.child(
                button(label, false).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(actor) = &this.selected
                        && !actor.has(kind)
                    {
                        cx.emit(kind.add(&actor.id, this.three_d));
                    }
                })),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests;
