//! Where a screen stands in the scene: what the inspector shows for a screen
//! picked in the scene view or the Actors panel. The fields are `UiSpace`'s
//! own, so a new one shows up here by itself.
use super::Inspector;
use super::components::model::Spec;
use crate::plugins::picker;
use blockloom_core::ui_space::UiSpace;
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_gpui::property_form::{PropertyEvent, StitchPropertyForm};
use gpui::{prelude::*, *};
use serde_json::{Value, json};

pub(super) struct Panel {
    path: String,
    space: Value,
    schema: Spec,
    form: Entity<StitchPropertyForm>,
    picker: Entity<picker::Picker>,
    _edited: Subscription,
}

/// The screen selected instead of an actor, and its place.
fn selected(state: &Value) -> Option<(String, Value)> {
    let path = state["selected_screen"].as_str()?;
    let layers = |list: &Value| list.as_array().cloned().unwrap_or_default();
    let project = &state["project"];
    let layer = layers(&project["world"]["screens"])
        .into_iter()
        .chain(layers(&project["settings"]["screens"]))
        .find(|layer| layer["screen"] == path)?;
    // One drawn flat on the window leaves its place out.
    let space: UiSpace = serde_json::from_value(layer["space"].clone()).unwrap_or_default();
    Some((path.to_owned(), json!(space)))
}

/// `pause menu` for `assets/ui/pause menu.blockui`.
pub(crate) fn name(path: &str) -> &str {
    let file = path.rsplit('/').next().unwrap_or(path);
    file.strip_suffix(".blockui").unwrap_or(file)
}

impl Panel {
    pub(super) fn set_width(&self, width: f64, cx: &mut Context<Inspector>) {
        self.form.update(cx, |form, cx| {
            form.width = width;
            cx.notify();
        });
    }

    pub(super) fn view(
        &self,
        panel: Div,
        inspector: &Inspector,
        window: &mut Window,
        cx: &mut Context<Inspector>,
    ) -> Div {
        let kit = &inspector.kit;
        let heading = div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(px(28.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Screen"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(kit.c("textDim"))
                    .child(name(&self.path).to_owned()),
            );
        let hint = if self.space["on"] == "Window" {
            "Drawn flat over the game. Put it on something else to place it in the scene."
        } else {
            "Move, turn and size it in the scene view, or here."
        };
        panel
            .child(heading)
            .child(
                div()
                    .id("screen-place")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .list_scroll_y(window, cx)
                    .text_size(px(12.))
                    .child(div().text_color(kit.c("textDim")).child(hint))
                    .child(self.form.clone()),
            )
            .child(self.picker.clone())
    }
}

impl Inspector {
    pub(super) fn sync_screen(&mut self, state: &Value, cx: &mut Context<Self>) {
        let Some((path, space)) = selected(state) else {
            if self.screen.take().is_some() {
                cx.notify();
            }
            return;
        };
        if let Some(panel) = self.screen.as_mut().filter(|panel| panel.path == path) {
            if panel.space != space {
                panel.form.update(cx, |form, cx| {
                    form.form.value = panel.schema.display(&json!({"space": space}));
                    cx.notify();
                });
                panel.space = space;
                cx.notify();
            }
            return;
        }
        let schema = Spec::of::<UiSpace>("space");
        let fields = schema.form(&json!({"space": space}));
        let picker = cx.new(|_| picker::Picker::new(self.kit.clone(), state));
        let width = (self.width - 24.).max(176.);
        let form = cx.new(|_| picker::form(&picker, self.kit.clone(), fields, width));
        let edited = cx.subscribe(&form, |this, _, event: &PropertyEvent, cx| {
            let Some(panel) = &mut this.screen else {
                return;
            };
            let PropertyEvent::Changed(value) = event;
            let before = json!({"space": panel.space});
            let after = panel.schema.record(&before, value.clone());
            if after == before {
                return;
            }
            // What the form shows is what it became, after a refused edit too.
            if serde_json::from_value::<UiSpace>(after["space"].clone()).is_ok() {
                panel.space = after["space"].clone();
                let args = json!({"path": panel.path, "space": panel.space});
                cx.emit(("place_screen", args));
            }
            let shown = panel.schema.display(&json!({"space": panel.space}));
            panel.form.update(cx, |form, cx| {
                form.form.value = shown;
                cx.notify();
            });
        });
        self.screen = Some(Panel {
            path,
            space,
            schema,
            form,
            picker,
            _edited: edited,
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Spec, UiSpace, name, selected};
    use serde_json::json;

    #[test]
    fn a_picked_screens_place_is_read_whole_and_written_back() {
        let state = json!({
            "selected_screen": "assets/ui/wrist menu.blockui",
            "project": {"world": {"screens": [
                {"screen": "assets/ui/hud.blockui"},
                {"screen": "assets/ui/wrist menu.blockui",
                 "space": {"on": "LeftHand", "position": [0.0, 0.1, 0.0]}},
            ]}},
        });
        let (path, space) = selected(&state).unwrap();
        assert_eq!(name(&path), "wrist menu");
        // What the document leaves out reads as its default.
        assert_eq!(space["on"], "LeftHand");
        assert_eq!(space["width"], 1.0);

        let schema = Spec::of::<UiSpace>("space");
        let before = json!({"space": space});
        let mut shown = schema.display(&before);
        assert_eq!(shown["position"]["1"], json!(space["position"][1]));
        shown["position"]["1"] = json!(0.25);
        let after = schema.record(&before, shown);
        let next: UiSpace = serde_json::from_value(after["space"].clone()).unwrap();
        assert_eq!(next.position, [0.0, 0.25, 0.0]);
        assert!(selected(&json!({"project": {}})).is_none());
    }
}
