//! What the selected character is up to while the game plays: its target,
//! where it last saw it, its approach and its job.
use super::{Inspector, Value};
use gpui::{FontWeight, prelude::*, *};

/// The selected actor's rows in a run's status, or null.
pub(crate) fn of<'a>(status: &'a Value, actor: &str) -> &'a Value {
    status["characters"]
        .as_array()
        .and_then(|all| all.iter().find(|one| one["actor"] == actor))
        .map_or(&Value::Null, |one| &one["lines"])
}

impl Inspector {
    pub(super) fn sync_live(&mut self, state: &Value, cx: &mut Context<Self>) {
        let actor = state["selected_actor"].as_str().unwrap_or_default();
        let next = if state["running"] == true {
            of(&state["status"], actor)
        } else {
            &Value::Null
        };
        if self.live != *next {
            self.live = next.clone();
            cx.notify();
        }
    }

    pub(super) fn live_lines(&self, body: Stateful<Div>) -> Stateful<Div> {
        let Some(lines) = self.live.as_array().filter(|lines| !lines.is_empty()) else {
            return body;
        };
        let kit = &self.kit;
        let mut rows = div()
            .id("live-character")
            .flex_none()
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .border_1()
            .border_color(kit.c("borderSoft"))
            .rounded(px(4.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("While playing"),
            );
        for line in lines {
            let text = |key: &str| line[key].as_str().unwrap_or_default().to_owned();
            rows = rows.child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        div()
                            .flex_none()
                            .w(px(62.))
                            .text_color(kit.c("textDim"))
                            .child(text("label")),
                    )
                    .child(div().flex_1().min_w_0().child(text("text"))),
            );
        }
        body.child(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::of;
    use serde_json::{Value, json};

    #[test]
    fn rows_belong_to_the_selected_actor_only() {
        let status = json!({"characters":[
            {"actor":"guard","lines":[{"label":"Target","text":"Hero, in sight"}]},
            {"actor":"loom","lines":[{"label":"Worker","text":"Ada"}]}]});
        assert_eq!(of(&status, "loom")[0]["text"], "Ada");
        assert!(of(&status, "tree").is_null());
        assert!(of(&Value::Null, "guard").is_null());
    }
}
