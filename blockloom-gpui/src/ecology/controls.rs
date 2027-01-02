//! Fields, lists and buttons of the panel, and what typing in them does.
use super::*;
use crate::workspace::tool_with_id;
use blockstitch_view::controls::{Combo, Control, Field as TextField};

/// Values with the words for them.
pub(super) type Options = Vec<(String, String)>;

pub(super) const PRESETS: [(RulePreset, &str); 8] = [
    (RulePreset::Shelter, "Sheltered behind"),
    (RulePreset::Understory, "Under"),
    (RulePreset::Cluster, "Clustered round"),
    (RulePreset::KeepOff, "Keep off"),
    (RulePreset::Debris, "Left by the tide"),
    (RulePreset::PathEdge, "Worn down beside"),
    (RulePreset::Exposed, "Out of the wind"),
    (RulePreset::Painted, "Where a mask is painted"),
];
const SOURCES: [(RuleSource, &str); 8] = [
    (RuleSource::Layer, "Distance to a layer"),
    (RuleSource::Actor, "Distance to an actor"),
    (RuleSource::Corridor, "Distance to a corridor"),
    (RuleSource::Paint, "Distance to paint"),
    (RuleSource::Mask, "A painted mask"),
    (RuleSource::Shore, "Distance from the shore"),
    (RuleSource::Height, "Height over the water"),
    (RuleSource::Shelter, "Shelter from the wind"),
];
const SIDES: [(RuleSide, &str); 3] = [
    (RuleSide::Around, "All round"),
    (RuleSide::Lee, "Behind it, out of the wind"),
    (RuleSide::Windward, "Before it, in the wind"),
];
const EFFECTS: [(RuleEffect, &str); 5] = [
    (RuleEffect::Only, "Grow only there"),
    (RuleEffect::More, "Grow more there"),
    (RuleEffect::Less, "Grow less there"),
    (RuleEffect::Grow, "Grow there all the same"),
    (RuleEffect::Resize, "Change size there"),
];

fn options<T>(list: &[(T, &str)]) -> Options {
    let numbered = list.iter().enumerate();
    numbered
        .map(|(n, (_, label))| (n.to_string(), label.to_string()))
        .collect()
}

fn place<T: PartialEq>(list: &[(T, &str)], value: &T) -> String {
    let at = list.iter().position(|(v, _)| v == value);
    at.unwrap_or_default().to_string()
}

pub(super) fn number(v: f32) -> String {
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl EcologyPanel {
    /// The settings of the rule that is out: path, label, value, and for a
    /// list its choices.
    pub(super) fn settings(&self) -> Vec<(&'static str, &'static str, String, Option<Options>)> {
        let Some(rule) = self.picked_rule() else {
            return vec![];
        };
        let named = |names: Vec<String>, none: Option<&str>| {
            let none = none.map(|label| (String::new(), label.to_string()));
            let names = names.into_iter().map(|n| (n.clone(), n));
            none.into_iter().chain(names).collect::<Options>()
        };
        let share = rule.source.is_share();
        let unit = |metres, percent| if share { percent } else { metres };
        let mut out = vec![
            ("name", "Name", rule.name.clone(), None),
            (
                "source",
                "Measures",
                place(&SOURCES, &rule.source),
                Some(options(&SOURCES)),
            ),
        ];
        if rule.source != RuleSource::Shelter {
            let water = matches!(rule.source, RuleSource::Shore | RuleSource::Height);
            let list = named(
                self.can_follow(rule.source),
                water.then_some("The first water there is"),
            );
            out.push(("of", "Follows", rule.of.clone(), Some(list)));
        }
        if rule.source.is_things() {
            let side = place(&SIDES, &rule.side);
            out.push(("side", "On which side", side, Some(options(&SIDES))));
        }
        out.extend([
            (
                "from",
                unit("From (m)", "From (0 to 1)"),
                number(rule.from),
                None,
            ),
            ("to", unit("To (m)", "To (0 to 1)"), number(rule.to), None),
            (
                "fade",
                unit("Fades over (m)", "Fades over (0 to 1)"),
                number(rule.fade),
                None,
            ),
            (
                "effect",
                "Makes it",
                place(&EFFECTS, &rule.effect),
                Some(options(&EFFECTS)),
            ),
        ]);
        let amount = match rule.effect {
            RuleEffect::Only => Some("How strictly (0 to 1)"),
            RuleEffect::More => Some("How much more (times)"),
            RuleEffect::Less => Some("How much goes (0 to 1)"),
            RuleEffect::Grow => Some("How full (0 to 1)"),
            RuleEffect::Resize => None,
        };
        out.extend(amount.map(|label| ("amount", label, number(rule.amount), None)));
        out.push(("size", "Size there (times)", number(rule.size), None));
        out
    }

    /// Writes any field still being typed in.
    pub(super) fn finish_fields(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<_> = self.inputs.keys().cloned().collect();
        keys.iter().for_each(|path| self.finish_field(path, cx));
    }

    fn finish_field(&mut self, path: &str, cx: &mut Context<Self>) {
        let owner = self.owner();
        let Some(input) = self.inputs.get_mut(path) else {
            return;
        };
        let Some(raw) = input.control.read(cx).text() else {
            return;
        };
        if raw == input.value || input.owner != owner {
            return;
        }
        // Put back, and filled again from the document if this goes through.
        let was = input.value.clone();
        input.control.update(cx, |c, cx| c.set_text(&was, cx));
        self.put(path, raw.trim(), cx);
    }

    fn owner(&self) -> (String, LayerRef, Option<usize>) {
        (self.open.clone().unwrap_or_default(), self.pick, self.rule)
    }

    fn put(&mut self, path: &str, raw: &str, cx: &mut Context<Self>) {
        let layer = self.pick;
        let parsed = raw.replace(',', ".").parse::<f32>().ok();
        let parsed = parsed.filter(|v| v.is_finite());
        if path == "layer-name" {
            let name = raw.to_string();
            self.change(EcologyEdit::RenameLayer { layer, name }, cx);
            return;
        }
        if let Some(mask) = path.strip_prefix("mask:").and_then(|n| n.parse().ok()) {
            let (name, keep_clear) = (Some(raw.to_string()), None);
            let edit = EcologyEdit::SetMask {
                mask,
                name,
                keep_clear,
            };
            self.change(edit, cx);
            return;
        }
        if path == "name" {
            let name = raw.to_string();
            self.edit_rule(cx, |rule| rule.name = name);
            return;
        }
        let Some(value) = parsed else {
            self.refused = Some("Write a number".into());
            cx.notify();
            return;
        };
        match path {
            "wind" => {
                let (enabled, wind) = (None, Some(value));
                self.change(EcologyEdit::Settings { enabled, wind }, cx);
            }
            "from" => self.edit_rule(cx, |rule| rule.from = value),
            "to" => self.edit_rule(cx, |rule| rule.to = value),
            "fade" => self.edit_rule(cx, |rule| rule.fade = value),
            "amount" => self.edit_rule(cx, |rule| rule.amount = value),
            "size" => self.edit_rule(cx, |rule| rule.size = value),
            _ => {}
        }
    }

    /// Acts on the choice `index` of the list at `path`.
    fn chosen(&mut self, path: &str, index: usize, cx: &mut Context<Self>) {
        match path {
            "open" => {
                let asked = self.terrains.get(index).map(|(id, _)| id.clone());
                if asked.is_some() && asked != self.open {
                    self.finish_fields(cx);
                    self.show(asked.clone(), cx);
                    let args = json!({"actorId": asked});
                    cx.emit(Ask::Command {
                        cmd: "select_actor",
                        args,
                        token: None,
                    });
                }
            }
            "preset" => {
                self.preset = PRESETS[index.min(PRESETS.len() - 1)].0;
                cx.notify();
            }
            "source" => {
                let source = SOURCES[index.min(SOURCES.len() - 1)].0;
                let first = self.can_follow(source).first().cloned().unwrap_or_default();
                let share = source.is_share();
                self.edit_rule(cx, |rule| {
                    // Metres mean nothing as a share, nor a share as metres.
                    if rule.source.is_share() != share {
                        (rule.from, rule.to, rule.fade) = if share {
                            (0.5, 1.0, 0.5)
                        } else {
                            (0.0, 2.0, 2.0)
                        };
                    }
                    (rule.source, rule.of) = (source, first);
                });
            }
            "of" => {
                let list = self.settings().into_iter().find(|s| s.0 == "of");
                let of = list.and_then(|s| s.3?.into_iter().nth(index));
                if let Some((of, _)) = of {
                    self.edit_rule(cx, |rule| rule.of = of);
                }
            }
            "side" => {
                let side = SIDES[index.min(SIDES.len() - 1)].0;
                self.edit_rule(cx, |rule| rule.side = side);
            }
            "effect" => {
                let effect = EFFECTS[index.min(EFFECTS.len() - 1)].0;
                self.edit_rule(cx, |rule| rule.effect = effect);
            }
            _ => {}
        }
    }

    pub(super) fn input(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        width: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let (kit, owner) = (self.kit.clone(), self.owner());
        let key = path.to_string();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let field = TextField {
                    enabled: true,
                    font_size: Some(12.),
                    ..Default::default()
                };
                let mut field = StitchControl::new(Control::Field(field), kit, window, cx);
                field.size = Some((width, 26.));
                field.set_accessible_name(Some(label.into()), cx);
                field
            });
            cx.subscribe_in(
                &control,
                window,
                move |this, _, event: &ControlEvent, window, cx| {
                    if matches!(
                        event,
                        ControlEvent::Accepted | ControlEvent::EditingFinished
                    ) {
                        this.finish_field(&key, cx);
                    }
                    if matches!(event, ControlEvent::Accepted) {
                        this.focus.focus(window, cx);
                    }
                },
            )
            .detach();
            Input {
                control,
                owner: owner.clone(),
                value: String::new(),
            }
        });
        if input.owner != owner || input.value != value {
            input.owner = owner;
            input.value = value.into();
            input
                .control
                .update(cx, |field, cx| field.set_text(&input.value, cx));
        }
        input.control.clone()
    }

    /// A list to choose from. What was chosen goes to [`Self::chosen`].
    pub(super) fn combo(
        &mut self,
        path: &str,
        label: &str,
        value: &str,
        mut options: Options,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<StitchControl> {
        let at = options.iter().position(|(v, _)| v == value);
        let index = at.unwrap_or_else(|| {
            options.push((value.into(), format!("{value} (missing)")));
            options.len() - 1
        });
        let next = Combo {
            enabled: true,
            model: options.iter().map(|(_, label)| label.clone()).collect(),
            current_index: index,
            font_size: Some(12.),
            ..Default::default()
        };
        let (kit, owner) = (self.kit.clone(), self.owner());
        let key = path.to_string();
        let input = self.inputs.entry(key.clone()).or_insert_with(|| {
            let control = cx.new(|cx| {
                let mut view = StitchControl::new(Control::Combo(next.clone()), kit, window, cx);
                view.set_accessible_name(Some(label.into()), cx);
                view.size = Some((200., 26.));
                view
            });
            cx.subscribe(&control, move |this, _, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event {
                    this.finish_fields(cx);
                    this.chosen(&key, *index, cx);
                }
            })
            .detach();
            Input {
                control,
                owner: owner.clone(),
                value: String::new(),
            }
        });
        input.owner = owner;
        let stale = matches!(&input.control.read(cx).control, Control::Combo(old)
            if old.model != next.model || old.current_index != next.current_index);
        if stale {
            input.control.update(cx, |view, cx| {
                view.control = Control::Combo(next);
                cx.notify();
            });
        }
        input.control.clone()
    }

    pub(super) fn button(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        glyph: &str,
        (active, worded): (bool, bool),
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        tool_with_id(&self.kit, id, label, glyph, active, worded)
            .tab_index(0)
            .h(px(24.))
            .when(!active, |d| d.bg(self.kit.c("panelRaised")))
            .on_click(cx.listener(move |this, _, window, cx| {
                // The row it sits on has a click of its own.
                cx.stop_propagation();
                this.focus.focus(window, cx);
                this.finish_fields(cx);
                run(this, cx);
            }))
    }

    pub(super) fn mark(
        &self,
        id: impl Into<ElementId>,
        label: &'static str,
        on: bool,
        cx: &Context<Self>,
        flip: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let accent = self.kit.c("accent");
        div()
            .id(id)
            .role(Role::CheckBox)
            .aria_label(label)
            .tab_index(0)
            .cursor_pointer()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(18.))
            .rounded(px(4.))
            .border_1()
            .border_color(if on { accent } else { self.kit.c("textDim") })
            .when(on, |d| {
                d.bg(accent)
                    .child(crate::frame::icon(&self.kit, "check", 12., "window"))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.finish_fields(cx);
                flip(this, cx);
            }))
    }

    pub(super) fn labeled(&self, label: &'static str, control: impl IntoElement) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(26.))
            .gap_2()
            // A narrow dock puts the label over what it names.
            .when(self.width < WIDE, |d| d.flex_wrap().gap_y(px(2.)))
            .child(
                div()
                    .w(px(150.))
                    .flex_none()
                    .text_color(self.kit.c("textDim"))
                    .child(label),
            )
            .child(control)
    }

    pub(super) fn line(&self, text: impl Into<SharedString>, tone: &str) -> Div {
        div()
            .flex_none()
            .text_color(self.kit.c(tone))
            .child(text.into())
    }
}
