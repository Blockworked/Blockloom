//! Show only the active environment overrides, in the runtime's blend order.
use super::{Editor, Page};
use blockloom_protocol::{VolumeStatus, VolumeTraceRow};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::Value;

fn percent(weight: f32) -> String {
    format!("{:.0}%", weight.clamp(0., 1.) * 100.)
}

fn trace_lines(status: &Value) -> impl Iterator<Item = (String, String, Vec<String>)> + '_ {
    status["volume_trace"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["steps"].as_array().is_some_and(|steps| !steps.is_empty()))
        .filter_map(|v| VolumeTraceRow::deserialize(v).ok())
        .map(|row| {
            let steps = row
                .steps
                .into_iter()
                .map(|step| {
                    format!(
                        "{} - {} of {} → {}",
                        step.volume,
                        percent(step.weight),
                        step.target,
                        step.after
                    )
                })
                .collect();
            (
                row.property.replace('_', " "),
                format!("{} → {}", row.base, row.result),
                steps,
            )
        })
}

impl Editor {
    pub(crate) fn inspecting_blend(&self) -> bool {
        let d = &self.workspace.scene.diagnostics;
        self.workspace.game_shown()
            && self.game.is_some()
            && d.open
            && d.page == Page::Lighting
            && self.state["running"] != true
            && self.state["project"]["world"]["mode"] == "ThreeD"
    }

    pub(super) fn blend_details(&self, frozen: bool) -> Div {
        let kit = &self.kit;
        let status = &self.state["status"];
        let dim = kit.c("textDim");
        let mut list = div()
            .flex()
            .flex_col()
            .gap_1()
            .text_size(px(11.))
            .text_color(dim)
            .border_t_1()
            .border_color(kit.c("borderSoft"))
            .pt_1()
            .child(
                div()
                    .text_color(kit.c("text"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Blending at the camera"),
            );
        if status.is_null() {
            return list.child("Waiting for the scene…");
        }
        let mut volumes = status["volumes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| VolumeStatus::deserialize(v).ok())
            .peekable();
        if volumes.peek().is_none() {
            return list.child("Only the project settings are active.");
        }
        for v in volumes {
            let overrides = if v.overrides.is_empty() {
                "No overrides".to_owned()
            } else {
                v.overrides.join(", ").replace('_', " ")
            };
            list = list
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_color(kit.c("text"))
                                .child(v.name),
                        )
                        .child(format!("Priority {}", v.priority))
                        .child(div().text_color(kit.c("accent")).child(percent(v.weight))),
                )
                .child(
                    div().h(px(3.)).w_full().bg(kit.c("border")).child(
                        div()
                            .h_full()
                            .w(relative(v.weight.clamp(0., 1.)))
                            .bg(kit.c("accent")),
                    ),
                )
                .child(overrides);
        }
        if frozen {
            let mut trace = trace_lines(status).peekable();
            if trace.peek().is_none() {
                return list.child("No properties changed in this blend.");
            }
            for (name, summary, steps) in trace {
                list = list
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(div().text_color(kit.c("text")).child(name))
                            .child(div().text_color(kit.c("accent")).child(summary)),
                    )
                    .children(steps.into_iter().map(|step| div().pl_2().child(step)));
            }
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::trace_lines;
    use serde_json::json;

    #[test]
    fn trace_retains_runtime_order_and_skips_unchanged_properties() {
        let status = json!({"volume_trace":[
            {"property":"ao","base":"off","steps":[],"result":"off"},
            {"property":"ambient_brightness","base":"100","steps":[
                {"volume":"World","weight":0.25,"target":"200","after":"125"},
                {"volume":"Cave","weight":0.5,"target":"25","after":"75"}],"result":"75"}]});
        let rows: Vec<_> = trace_lines(&status).collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "ambient brightness");
        assert_eq!(rows[0].1, "100 → 75");
        assert_eq!(
            rows[0].2,
            ["World - 25% of 200 → 125", "Cave - 50% of 25 → 75"]
        );
    }
}
