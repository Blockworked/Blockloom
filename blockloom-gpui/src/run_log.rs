//! Docked output for both the code editor and the native game surface.
use crate::Editor;
use blockstitch_gpui::controls::{ControlEvent, Kit, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use serde_json::Value;
use std::rc::Rc;

#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Errors,
    Says,
    Other,
}

fn failed(row: &Value) -> bool {
    row["level"] == "error" || row["kind"] == "error"
}

impl Filter {
    fn includes(self, row: &Value, query: &str) -> bool {
        let kind = match self {
            Self::All => true,
            Self::Errors => failed(row),
            Self::Says => row["kind"] == "say",
            Self::Other => !failed(row) && row["kind"] != "say",
        };
        kind && (query.is_empty()
            || ["actor", "text"].iter().any(|key| {
                row[*key]
                    .as_str()
                    .is_some_and(|s| s.to_lowercase().contains(query))
            }))
    }
}

fn timestamp(seconds: Option<f64>) -> String {
    let Some(t) = seconds.filter(|t| *t >= 0.) else {
        return String::new();
    };
    let tenths = (t * 10.).round() as u64;
    if tenths >= 600 {
        format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
    } else {
        format!("{}.{}", tenths / 10, tenths % 10)
    }
}

#[derive(Default)]
struct Lines {
    rows: Vec<Value>,
    pending: Option<Vec<Value>>,
    paused: bool,
    filter: Filter,
    query: String,
    visible: Vec<usize>,
    errors: usize,
}

impl Lines {
    fn update(&mut self, rows: Vec<Value>) {
        if self.paused && !rows.is_empty() {
            // Each event is the whole bounded log, including folded repetitions.
            self.pending = Some(rows);
        } else {
            self.pending = None;
            self.rows = rows;
            self.refilter();
        }
    }

    fn refilter(&mut self) {
        self.errors = self.rows.iter().filter(|row| failed(row)).count();
        self.visible.clear();
        self.visible.extend(
            self.rows
                .iter()
                .enumerate()
                .filter_map(|(i, row)| self.filter.includes(row, &self.query).then_some(i)),
        );
    }

    fn pause(&mut self, paused: bool) {
        self.paused = paused;
        if !paused && let Some(latest) = self.pending.take() {
            self.update(latest);
        }
    }
}

pub enum Action {
    Clear,
    Tests,
}
pub struct RunLog {
    kit: Rc<Kit>,
    search: Entity<StitchControl>,
    scroll: UniformListScrollHandle,
    lines: Lines,
    detail: Option<Value>,
    leaf_width: f64,
}
impl EventEmitter<Action> for RunLog {}

impl Editor {
    pub(crate) fn ensure_log(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<RunLog> {
        if let Some(view) = &self.run_log {
            return view.clone();
        }
        let view = cx.new(|cx| RunLog::new(self.kit.clone(), &self.state, window, cx));
        cx.subscribe_in(
            &view,
            window,
            |this, _, action: &Action, window, cx| match action {
                Action::Clear => this.request("clear_log", serde_json::json!({}), cx),
                Action::Tests => this.run_tests(window, cx),
            },
        )
        .detach();
        self.run_log = Some(view.clone());
        view
    }

    pub(super) fn toggle_log(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_dock_panel(crate::workspace::PanelId::RunLog, window, cx);
    }

    pub(super) fn show_output(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal_dock_panel(crate::workspace::PanelId::RunLog, window, cx);
        let log = self.ensure_log(window, cx);
        log.update(cx, |log, cx| {
            log.search.update(cx, |s, cx| s.set_text("", cx));
            log.lines.query.clear();
            log.lines.filter = Filter::All;
            log.lines.pause(false);
            log.refilter(cx);
        });
    }

    /// Opens the log on what went wrong.
    pub(super) fn show_errors(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_output(window, cx);
        self.ensure_log(window, cx).update(cx, |log, cx| {
            log.lines.filter = Filter::Errors;
            log.refilter(cx);
        });
    }

    pub(super) fn run_tests(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_output(window, cx);
        self.request("run_tests", serde_json::json!({}), cx);
    }
}

impl RunLog {
    fn new(kit: Rc<Kit>, state: &Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    enabled: true,
                    placeholder_text: "Find in the log".into(),
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            field.size = Some((145., 27.));
            field.set_accessible_name(Some("Find in the log".into()), cx);
            field
        });
        cx.subscribe(&search, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(text) = event {
                this.lines.query = text.trim().to_lowercase();
                this.refilter(cx);
            }
        })
        .detach();
        let mut log = Self {
            kit,
            search,
            scroll: UniformListScrollHandle::new(),
            lines: Lines::default(),
            detail: None,
            leaf_width: 0.,
        };
        log.sync(state, cx);
        log
    }

    pub(crate) fn set_width(&mut self, width: f64, cx: &mut Context<Self>) {
        if (self.leaf_width - width).abs() >= 1. {
            self.leaf_width = width;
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
                    placeholder_text: "Find in the log".into(),
                    ..Default::default()
                }),
                kit,
                window,
                cx,
            );
            field.size = Some((145., 27.));
            field.set_accessible_name(Some("Find in the log".into()), cx);
            field
        });
        cx.subscribe(&self.search, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Edited(text) = event {
                this.lines.query = text.trim().to_lowercase();
                this.refilter(cx);
            }
        })
        .detach();
        cx.notify();
    }

    pub fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let following = self.scroll.is_scrolled_to_end() != Some(false);
        let rows = state["log"].as_array().cloned().unwrap_or_default();
        if rows.is_empty() {
            self.detail = None;
        }
        self.lines.update(rows);
        if following && !self.lines.paused {
            self.scroll.scroll_to_bottom();
        }
        cx.notify();
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        self.lines.refilter();
        self.detail = None;
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn button(&self, label: &'static str) -> Stateful<Div> {
        let hover = self.kit.c("hover");
        div()
            .id(label)
            .h(px(26.))
            .px_1p5()
            .rounded(px(5.))
            .flex_none()
            .flex()
            .items_center()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
    }

    fn row(&self, i: usize, cx: &Context<Self>) -> Stateful<Div> {
        let row = &self.lines.rows[self.lines.visible[i]];
        let text = row["text"].as_str().unwrap_or_default();
        let count = row["count"].as_u64().unwrap_or(1);
        let dim = self.kit.c("textDim");
        let hover = self.kit.c("hover");
        let detail = row.clone();
        div()
            .id(("log-line", i))
            .w_full()
            .h(px(23.))
            .px_2()
            .flex()
            .gap_2()
            .items_center()
            .when(failed(row), |s| {
                s.bg(self.kit.c("dangerBackground"))
                    .text_color(self.kit.c("danger"))
            })
            .hover(move |s| s.bg(hover))
            .cursor_pointer()
            .child(
                div()
                    .w(px(56.))
                    .flex_none()
                    .text_right()
                    .text_color(dim)
                    .font_family("monospace")
                    .child(timestamp(row["time"].as_f64())),
            )
            .child(
                div()
                    .w(px(104.))
                    .flex_none()
                    .truncate()
                    .text_color(dim)
                    .child(row["actor"].as_str().unwrap_or_default().to_owned()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family("monospace")
                    .child(text.lines().next().unwrap_or_default().to_owned()),
            )
            .when(count > 1, |s| s.child(format!("×{count}")))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.detail = Some(detail.clone());
                cx.notify();
            }))
    }
}

impl Render for RunLog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let width = if self.leaf_width > 0. {
            self.leaf_width
        } else {
            f64::from(window.viewport_size().width)
        };
        let panel = div()
            .size_full()
            .bg(kit.c("panel"))
            .text_size(px(12.))
            .flex()
            .flex_col()
            .overflow_hidden();
        let mut bar = div()
            .flex()
            .items_center()
            .h(px(36.))
            .flex_none()
            .px_2()
            .gap_1();
        if let Some(row) = &self.detail {
            let text = row["text"].as_str().unwrap_or_default().to_owned();
            let copy = text.clone();
            let source = row["path"]
                .as_str()
                .map(|path| format!("{}:{}", path, row["line"].as_u64().unwrap_or(1)));
            return panel
                .child(
                    bar.child(self.button("Back").child("Back").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.detail = None;
                            cx.notify();
                        },
                    )))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(row["actor"].as_str().unwrap_or_default().to_owned())
                            .children(source),
                    )
                    .child(self.button("Copy").child("Copy").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    })),
                )
                .child(
                    div()
                        .id("log-message")
                        .flex_1()
                        .min_h_0()
                        .list_scroll_y(window, cx)
                        .px_3()
                        .font_family("monospace")
                        .child(text),
                );
        }
        for (filter, label) in [
            (Filter::All, "All"),
            (Filter::Errors, "Errors"),
            (Filter::Says, "Says"),
            (Filter::Other, "Other"),
        ] {
            let selected = self.lines.filter == filter;
            let title = if filter == Filter::Errors && self.lines.errors > 0 {
                format!("Errors ({})", self.lines.errors)
            } else {
                label.into()
            };
            bar = bar.child(
                self.button(label)
                    .when(selected, |s| {
                        s.text_color(kit.c("accent")).bg(kit.c("field"))
                    })
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lines.filter = filter;
                        this.refilter(cx);
                    })),
            );
        }
        let paused = self.lines.paused;
        let pause = if paused { "Resume log" } else { "Pause log" };
        bar =
            bar.child(self.search.clone())
                .child(div().flex_1())
                .when(width >= 560., |s| {
                    s.child(
                        self.button("Run tests")
                            .child("Run tests")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Tests))),
                    )
                })
                .child(self.button(pause).child(pause).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.lines.pause(!paused);
                        if paused {
                            this.scroll.scroll_to_bottom();
                        }
                        cx.notify();
                    },
                )))
                .child(
                    self.button("Clear")
                        .child("Clear")
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Clear))),
                );
        let body = div().flex_1().min_h_0().overflow_hidden();
        let body = if self.lines.visible.is_empty() {
            body.flex()
                .items_center()
                .justify_center()
                .text_color(kit.c("textDim"))
                .child(if self.lines.rows.is_empty() {
                    "No output yet"
                } else {
                    "No matching lines"
                })
        } else {
            body.child(
                blockstitch_gpui::list_scroll::vertical_list(
                    uniform_list(
                        "run-log",
                        self.lines.visible.len(),
                        cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                            range.map(|i| this.row(i, cx)).collect()
                        }),
                    ),
                    &self.scroll,
                    window,
                    cx,
                )
                .size_full(),
            )
        };
        panel.child(bar).child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::{Filter, Lines, timestamp};
    use serde_json::json;

    #[test]
    fn pause_keeps_the_view_and_resume_uses_the_latest_bounded_log() {
        let mut lines = Lines::default();
        let say = |count| json!({"kind":"say","actor":"Ball","text":"Hello","count":count});
        lines.update(vec![say(1)]);
        lines.pause(true);
        lines.update(vec![say(2)]);
        lines.update(vec![say(3), json!({"kind":"error"})]);
        assert_eq!(lines.rows, [say(1)]);
        lines.pause(false);
        assert_eq!(lines.rows[0]["count"], 3);
        assert_eq!(lines.errors, 1);
        lines.pause(true);
        lines.update(vec![say(4)]);
        lines.update(vec![]);
        lines.pause(false);
        assert!(lines.visible.is_empty() && lines.rows.is_empty());
    }

    #[test]
    fn filters_search_both_actor_and_message_and_accept_legacy_errors() {
        let mut lines = Lines::default();
        lines.update(vec![
            json!({"kind":"error","text":"Ball missing"}),
            json!({"kind":"script","level":"error","actor":"Ball"}),
            json!({"kind":"info","text":"Passed"}),
            json!({"kind":"say","actor":"Ball"}),
        ]);
        assert_eq!(lines.errors, 2);
        for (filter, query, expected) in [
            (Filter::Errors, "ball", vec![0, 1]),
            (Filter::Other, "", vec![2]),
            (Filter::Says, "ball", vec![3]),
            (Filter::All, "missing", vec![0]),
        ] {
            lines.filter = filter;
            lines.query = query.into();
            lines.refilter();
            assert_eq!(lines.visible, expected);
        }
        assert_eq!(timestamp(None), "");
        assert_eq!(timestamp(Some(3.12)), "3.1");
        assert_eq!(timestamp(Some(59.99)), "1:00.0");
    }
}
