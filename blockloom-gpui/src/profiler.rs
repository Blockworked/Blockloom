//! Live render diagnostics from the runtime's status stream.
use crate::{Editor, sidebar};
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::{
    collections::{BTreeMap, VecDeque},
    rc::Rc,
};

const KEEP: usize = 30;

struct Series {
    unit: String,
    values: VecDeque<f64>,
    seen: bool,
}

impl Series {
    fn new(unit: &str) -> Self {
        Self {
            unit: unit.into(),
            values: VecDeque::with_capacity(KEEP),
            seen: false,
        }
    }

    fn record(&mut self, unit: &str, value: f64) {
        if self.unit != unit {
            self.unit = unit.into();
            self.values.clear();
        }
        if self.seen {
            self.values.pop_back();
        }
        if self.values.len() == KEEP {
            self.values.pop_front();
        }
        self.values.push_back(value);
        self.seen = true;
    }

    fn columns(&self) -> [String; 3] {
        let latest = self.values[self.values.len() - 1];
        let mean = self.values.iter().sum::<f64>() / self.values.len() as f64;
        let peak = self.values.iter().copied().fold(latest, f64::max);
        [latest, mean, peak].map(|value| format_metric(value, &self.unit))
    }
}

fn format_metric(value: f64, unit: &str) -> String {
    match unit {
        "bytes" => format!("{:.1} MiB", value / 1_048_576.),
        "ms" => format!("{value:.2} ms"),
        _ => {
            let number = if value.fract() == 0. {
                value.to_string()
            } else {
                format!("{value:.2}")
            };
            match unit {
                "" | "count" => number,
                _ => format!("{number} {unit}"),
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Row {
    Group(String),
    Metric(String),
}

#[derive(Default)]
struct Metrics {
    series: BTreeMap<String, Series>,
    rows: Vec<Row>,
    query: String,
    fps: Option<f64>,
    paused: bool,
    skipped: bool,
}

impl Metrics {
    fn filter(&mut self, query: &str) {
        self.query = query.trim().to_lowercase();
        self.rebuild();
    }

    fn rebuild(&mut self) {
        self.rows.clear();
        let mut group = None;
        for name in self.series.keys() {
            if !self.query.is_empty() && !name.to_lowercase().contains(&self.query) {
                continue;
            }
            let section = name.split_once('/').map_or("Other", |(section, _)| section);
            if group != Some(section) {
                group = Some(section);
                self.rows.push(Row::Group(section.to_owned()));
            }
            self.rows.push(Row::Metric(name.clone()));
        }
    }

    fn record(&mut self, status: &Value) -> bool {
        if self.paused {
            self.skipped = true;
            return false;
        }
        self.fps = status["fps"].as_f64().filter(|n| n.is_finite() && *n > 0.);
        let mut changed = false;
        for metric in status["render_metrics"].as_array().into_iter().flatten() {
            let (Some(name), Some(value)) = (metric["name"].as_str(), metric["value"].as_f64())
            else {
                continue;
            };
            if name.is_empty() || !value.is_finite() {
                continue;
            }
            let unit = metric["unit"].as_str().unwrap_or_default();
            let series = match self.series.get_mut(name) {
                Some(series) => series,
                None => {
                    changed = true;
                    self.series
                        .entry(name.into())
                        .or_insert_with(|| Series::new(unit))
                }
            };
            series.record(unit, value);
        }
        // Drop metrics that disappeared. Reuse the row index on ordinary samples.
        let previous_len = self.series.len();
        self.series.retain(|_, s| std::mem::take(&mut s.seen));
        if changed || self.series.len() != previous_len {
            self.rebuild();
        }
        true
    }

    fn toggle_pause(&mut self, status: &Value) {
        self.paused = !self.paused;
        if !self.paused && std::mem::take(&mut self.skipped) {
            self.record(status);
        }
    }
}

enum Action {
    Pause,
}

pub(super) struct Profiler {
    kit: Rc<Kit>,
    search: Entity<StitchControl>,
    scroll: UniformListScrollHandle,
    metrics: Metrics,
}

impl EventEmitter<Action> for Profiler {}

impl Editor {
    pub(crate) fn ensure_profiler(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<Profiler> {
        if let Some(panel) = &self.profiler {
            return panel.clone();
        }
        let panel = cx.new(|cx| Profiler::new(self.kit.clone(), &self.state, window, cx));
        cx.subscribe_in(&panel, window, |this, source, event: &Action, _, cx| {
            if this.profiler.as_ref() != Some(source) {
                return;
            }
            match event {
                Action::Pause => source.update(cx, |panel, cx| {
                    panel.metrics.toggle_pause(&this.state["status"]);
                    cx.notify();
                }),
            }
        })
        .detach();
        self.profiler = Some(panel.clone());
        panel
    }

    pub(super) fn toggle_profiler(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_dock_panel(crate::workspace::PanelId::Profiler, window, cx);
    }
}

impl Profiler {
    fn new(kit: Rc<Kit>, state: &Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    enabled: true,
                    placeholder_text: "Filter metrics".into(),
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            field.size = Some((200., 27.));
            field.set_accessible_name(Some("Filter metrics".into()), cx);
            field
        });
        cx.subscribe(&search, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(query) = event {
                this.metrics.filter(query);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        let mut metrics = Metrics::default();
        metrics.record(&state["status"]);
        Self {
            kit,
            search,
            scroll: UniformListScrollHandle::new(),
            metrics,
        }
    }

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        if self.metrics.record(&state["status"]) {
            cx.notify();
        }
    }

    pub(crate) fn editing(&self, window: &Window, cx: &App) -> bool {
        self.search.focus_handle(cx).is_focused(window)
    }

    pub(crate) fn set_kit(&mut self, kit: Rc<Kit>, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.search.read(cx).text().unwrap_or_default();
        self.kit = kit.clone();
        self.search = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    text,
                    enabled: true,
                    placeholder_text: "Filter metrics".into(),
                    ..Default::default()
                }),
                kit,
                window,
                cx,
            );
            field.size = Some((200., 27.));
            field.set_accessible_name(Some("Filter metrics".into()), cx);
            field
        });
        cx.subscribe(&self.search, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(query) = event {
                this.metrics.filter(query);
                this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                cx.notify();
            }
        })
        .detach();
        cx.notify();
    }

    fn row(&self, index: usize) -> Stateful<Div> {
        let kit = &self.kit;
        let hover = kit.c("hover");
        let dim = kit.c("textDim");
        let row = div()
            .id(("profiler-row", index))
            .w_full()
            .h(px(22.))
            .flex()
            .items_center()
            .gap_2()
            .px_3();
        let label = div().flex_1().min_w_0().truncate();
        let column = || div().w(px(119.)).flex_none().text_right().truncate();
        match &self.metrics.rows[index] {
            Row::Group(name) => row
                .bg(kit.c("panelRaised"))
                .child(label.font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                .children(
                    ["Latest", "Average", "Peak"].map(|text| column().text_color(dim).child(text)),
                ),
            Row::Metric(name) => {
                let short = name.split_once('/').map_or(name.as_str(), |(_, tail)| tail);
                let [latest, mean, peak] = self.metrics.series[name].columns();
                let number = || column().font_family("monospace").text_size(px(11.));
                row.hover(move |s| s.bg(hover))
                    .child(label.pl_2().text_color(dim).child(short.to_owned()))
                    .child(number().child(latest))
                    .child(number().text_color(dim).child(mean))
                    .child(number().text_color(dim).child(peak))
            }
        }
    }
}

impl Render for Profiler {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let hover = kit.c("hover");
        let button = |id: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .px_1p5()
                .rounded(px(5.))
                .flex_none()
                .flex()
                .gap_1()
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
        };
        let (icon, action) = if self.metrics.paused {
            ("play", "Resume")
        } else {
            ("pause", "Pause")
        };
        let bar = div()
            .flex()
            .items_center()
            .h(px(36.))
            .flex_none()
            .px_2()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Profiler"))
            .child(self.search.clone())
            .child(div().flex_1())
            .when_some(self.metrics.fps, |bar, fps| {
                bar.child(
                    div()
                        .text_color(kit.c("textDim"))
                        .child(format!("{fps:.1} fps")),
                )
            })
            .child(
                button("profiler-pause")
                    .child(sidebar::icon(kit, icon))
                    .child(action)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Pause))),
            );
        let body = div().flex_1().min_h_0().overflow_hidden();
        let body = if self.metrics.rows.is_empty() {
            body.flex()
                .items_center()
                .justify_center()
                .text_color(kit.c("textDim"))
                .child(if !self.metrics.series.is_empty() {
                    "No matching metrics"
                } else if self.metrics.paused {
                    "Resume recording to see frame times."
                } else {
                    "Press Play to see what each part of the frame costs."
                })
        } else {
            body.child(
                blockstitch_gpui::list_scroll::vertical_list(
                    uniform_list(
                        "profiler-rows",
                        self.metrics.rows.len(),
                        cx.processor(|this, range: std::ops::Range<usize>, _, _| {
                            range.map(|index| this.row(index)).collect()
                        }),
                    ),
                    &self.scroll,
                    window,
                    cx,
                )
                .size_full(),
            )
        };
        div()
            .size_full()
            .bg(kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(bar)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{KEEP, Metrics, Row, format_metric};
    use serde_json::{Value, json};

    fn status(value: f64) -> Value {
        json!({
            "fps": 1000. / value,
            "render_metrics": [
                {"name":"loop/update", "value":value, "unit":"ms"},
                {"name":"memory/targets/game_view_minimum","value":1572864,"unit":"bytes"},
                {"name":"loop/main", "value":value + 1., "unit":"ms"},
            ]
        })
    }

    #[test]
    fn rolling_stats_drop_the_expired_peak_and_keep_fractional_units() {
        let mut metrics = Metrics::default();
        metrics.record(&status(500.));
        for i in 1..=KEEP {
            metrics.record(&status(i as f64));
        }
        let series = &metrics.series["loop/update"];
        assert_eq!(series.values.len(), KEEP);
        assert_eq!(series.columns(), ["30.00 ms", "15.50 ms", "30.00 ms"]);
        assert_eq!(
            metrics.series["memory/targets/game_view_minimum"].columns(),
            ["1.5 MiB"; 3]
        );
        assert_eq!(format_metric(5., "count"), "5");
        assert_eq!(format_metric(2.5, "count"), "2.50");
        assert_eq!(format_metric(3., "samples/pixel"), "3 samples/pixel");
        assert_eq!(format_metric(0.875, "ratio"), "0.88 ratio");
    }

    #[test]
    fn filtering_matches_full_paths_and_does_not_interrupt_recording() {
        let mut metrics = Metrics::default();
        metrics.record(&status(10.));
        metrics.filter(" LOOP/ ");
        assert_eq!(
            metrics.rows,
            [
                Row::Group("loop".into()),
                Row::Metric("loop/main".into()),
                Row::Metric("loop/update".into()),
            ]
        );
        metrics.filter("missing");
        assert!(metrics.rows.is_empty());
        metrics.record(&status(12.));
        metrics.filter("target");
        assert_eq!(
            metrics.rows,
            [
                Row::Group("memory".into()),
                Row::Metric("memory/targets/game_view_minimum".into()),
            ]
        );
        metrics.filter("");
        assert_eq!(metrics.rows.len(), 5);
        assert_eq!(
            metrics.series["loop/main"].columns(),
            ["13.00 ms", "12.00 ms", "13.00 ms"]
        );
    }

    #[test]
    fn pause_holds_latest_fps_and_history_then_resumes_from_current_status() {
        let mut metrics = Metrics::default();
        metrics.record(&status(10.));
        metrics.toggle_pause(&status(10.));
        assert!(!metrics.record(&status(90.)));
        assert!(!metrics.record(&status(20.)));
        assert_eq!(metrics.series["loop/update"].columns(), ["10.00 ms"; 3]);
        assert_eq!(metrics.fps, Some(100.));
        metrics.toggle_pause(&status(20.));
        assert_eq!(metrics.fps, Some(50.));
        assert_eq!(
            metrics.series["loop/update"].columns(),
            ["20.00 ms", "15.00 ms", "20.00 ms"]
        );
        metrics.toggle_pause(&status(20.));
        metrics.toggle_pause(&status(20.));
        assert_eq!(metrics.series["loop/update"].values.len(), 2);
    }

    #[test]
    fn unit_changes_and_missing_metrics_discard_stale_history() {
        let mut metrics = Metrics::default();
        metrics.record(&status(42.));
        metrics.record(&json!({"render_metrics":[
            {"name":"loop/main","value":1,"unit":"count"},
            {"name":"loop/main","value":2,"unit":"count"},
            {"name":"invalid","value":null,"unit":"bytes"},
        ]}));
        assert_eq!(metrics.series.len(), 1);
        assert_eq!(metrics.series["loop/main"].columns(), ["2"; 3]);
        metrics.record(&Value::Null);
        assert!(metrics.series.is_empty() && metrics.rows.is_empty());
        assert_eq!(metrics.fps, None);
        metrics.record(&status(12.));
        assert_eq!(metrics.series["loop/main"].columns(), ["13.00 ms"; 3]);
    }
}
