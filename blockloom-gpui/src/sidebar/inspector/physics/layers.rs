//! Both physics formats number layers from one. Keep the project's original
//! format and apply each toggle to the latest selection, including rapid clicks.
use super::{Inspector, Part, PropertyForm, Value, json};
use crate::palette::layer_label;
use blockloom_core::physics::layer_bit;
use gpui::{prelude::*, *};

#[derive(Clone, Copy)]
pub(super) struct Mask {
    bits: u32,
    slots: u8,
}

impl Mask {
    fn all(self) -> u32 {
        if self.slots == 8 { 255 } else { u32::MAX }
    }

    fn summary(self) -> String {
        match self.bits.count_ones() {
            0 => "No layers".into(),
            n if n == u32::from(self.slots) => "All layers".into(),
            n => format!("{n} of {} layers", self.slots),
        }
    }
}

#[derive(Clone, Copy)]
enum Edit {
    All,
    None,
    Toggle(u8),
}

impl Part {
    pub(super) fn mask(&self) -> Option<Mask> {
        match self {
            Self::Body(body) if body["body"] != "None" => Some(Mask {
                bits: body["collision_mask"].as_u64().unwrap_or(255) as u32,
                slots: 8,
            }),
            Self::Collider(collider) => Some(Mask {
                bits: collider["legacy_mask"]
                    .as_u64()
                    .unwrap_or(u64::from(u32::MAX)) as u32,
                slots: 32,
            }),
            _ => None,
        }
    }

    fn edit_mask(&mut self, edit: Edit) -> bool {
        let Some(mask) = self.mask() else {
            return false;
        };
        let next = match edit {
            Edit::All => mask.all(),
            Edit::None => 0,
            Edit::Toggle(n) if (1..=mask.slots).contains(&n) => mask.bits ^ layer_bit(n),
            _ => return false,
        };
        if mask.bits == next {
            return false;
        }
        match self {
            Self::Body(body) => body["collision_mask"] = json!(next),
            Self::Collider(collider) => {
                // An absent mask follows project rules for all 32 layers.
                if next == u32::MAX {
                    collider.as_object_mut().unwrap().remove("legacy_mask");
                } else {
                    collider["legacy_mask"] = json!(next);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn named_form(&self, three_d: bool, names: &[String]) -> PropertyForm {
        let mut form = self.form(three_d);
        for field in &mut form.fields {
            if !matches!(field["name"].as_str(), Some("collision_layer" | "layer")) {
                continue;
            }
            let count = field["options"].as_array().map_or(0, Vec::len);
            let labels = (1..=count.min(32) as u8)
                .map(|i| (i.to_string(), Value::String(layer_label(names, i))))
                .collect();
            field["ui"]["option_labels"] = Value::Object(labels);
        }
        form
    }
}

impl Inspector {
    fn change_layers(&mut self, key: &str, edit: Edit, cx: &mut Context<Self>) {
        let Some(actor) = &mut self.selected else {
            return;
        };
        let Some(part) = actor.physics.iter_mut().find(|p| p.key() == key) else {
            return;
        };
        if part.edit_mask(edit) {
            cx.emit(part.save(&actor.id));
            cx.notify();
        }
    }

    pub(super) fn layer_picker(
        &self,
        key: &str,
        names: &[String],
        mask: Mask,
        open: bool,
        cx: &Context<Self>,
    ) -> Div {
        let id = key.to_owned();
        let kit = &self.kit;
        let mut group = div().flex_none().flex().flex_col().gap_1().child(
            self.section(&format!("contacts-{key}"), "Collide with", "layers", open)
                .child(div().text_color(kit.c("textDim")).child(mask.summary()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(card) = this.cards.get_mut(&id) {
                        card.layers_open = !card.layers_open;
                        if card.layers_open {
                            this.reveal_section(&format!("contacts-{id}"));
                        }
                        cx.notify();
                    }
                })),
        );
        if !open {
            return group;
        }
        let mut presets = div().flex().gap_1();
        for (title, edit) in [("Select all", Edit::All), ("Clear all", Edit::None)] {
            let id = key.to_owned();
            presets = presets.child(
                crate::frame::action_button(
                    kit,
                    format!("layers-{key}-{title}"),
                    title,
                    false,
                    true,
                )
                .flex_1()
                .h(px(26.))
                .on_click(cx.listener(move |this, _, _, cx| this.change_layers(&id, edit, cx))),
            );
        }
        group = group.child(div().text_color(kit.c("textDim")).child(
            "Allow contact with actors on these layers. Both actors and the project must allow it."
        )).child(presets);
        for first in (1..=mask.slots).step_by(2) {
            let mut line = div().flex().gap_1();
            for i in first..=first + 1 {
                let id = key.to_owned();
                let on = mask.bits & layer_bit(i) != 0;
                let name = layer_label(names, i);
                let hover = kit.c("hover");
                let accent = kit.c("accent");
                let mark = div()
                    .size(px(14.))
                    .rounded(px(3.))
                    .flex_none()
                    .border_1()
                    .border_color(if on { accent } else { kit.c("border") })
                    .when(on, |d| {
                        d.bg(accent)
                            .child(crate::frame::icon(kit, "check", 12., "text"))
                    });
                line = line.child(
                    div()
                        .id(SharedString::from(format!("collide-{key}-{i}")))
                        .role(Role::CheckBox)
                        .aria_label(format!("Collide with {name}"))
                        .aria_toggled(if on { Toggled::True } else { Toggled::False })
                        .tab_index(0)
                        .cursor_pointer()
                        .flex_1()
                        .min_w_0()
                        .h(px(26.))
                        .flex()
                        .items_center()
                        .gap_1()
                        .px_1()
                        .rounded(px(4.))
                        .hover(move |s| s.bg(hover))
                        .focus_visible(move |s| s.bg(hover))
                        .child(mark)
                        .child(div().min_w_0().truncate().child(name))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change_layers(&id, Edit::Toggle(i), cx)
                        })),
                );
            }
            group = group.child(line);
        }
        group
    }
}

#[cfg(test)]
mod tests {
    use super::{Edit, Part, json};

    #[test]
    fn contact_picker_round_trips_high_layers_and_unrelated_fields() {
        let mut body = Part::Body(
            json!({"body":"Static","collision_layer":2,"collision_mask":255,"trigger":true}),
        );
        let form = body.named_form(false, &["Scenery".into(), "Enemies".into()]);
        let layer = form
            .fields
            .iter()
            .find(|f| f["name"] == "collision_layer")
            .unwrap();
        assert_eq!(layer["ui"]["option_labels"]["2"], "2 Enemies");
        assert!(!body.edit_mask(Edit::Toggle(9)));
        assert!(body.edit_mask(Edit::Toggle(8)));
        assert_eq!(body.mask().unwrap().bits, 127);
        assert!(body.edit_mask(Edit::None));
        assert!(body.edit_mask(Edit::Toggle(2)));
        let saved = body.save("hero").1;
        assert_eq!(saved["component"]["physics"]["collision_mask"], 2);
        assert_eq!(saved["component"]["physics"]["trigger"], true);

        let mut c = Part::Collider(json!({"id":"a","layer":32,"layer_overrides":{"priority":2}}));
        assert_eq!(c.mask().unwrap().summary(), "All layers");
        assert!(c.edit_mask(Edit::Toggle(32)));
        assert_eq!(c.mask().unwrap().bits, 0x7fff_ffff);
        assert!(c.edit_mask(Edit::All));
        assert_eq!(
            c.save("hero").1["collider"],
            json!({"id":"a","layer":32,"layer_overrides":{"priority":2}})
        );
    }
}
