//! Native tools share the stage, selection and the designer's undo transactions.
mod layouts;
mod timeline;
use super::{Designer, Interface, UiDocument, UiEdit, UiWidget, title};
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Combo, Control, Field};
use gpui::{prelude::*, *};
use serde_json::{Value, json};
use std::collections::HashMap;

pub(super) struct Request(pub Value);
impl EventEmitter<Request> for Designer {}

#[derive(Default, Copy, Clone, PartialEq)]
enum Panel {
    #[default]
    Inspector,
    Timeline,
    Layouts,
}

type Input = Entity<StitchControl>;

#[derive(Default)]
pub(super) struct Author {
    panel: Panel,
    inputs: HashMap<&'static str, Input>,
    layouts: layouts::Layouts,
    timeline: timeline::Timeline,
}

impl Author {
    pub(super) fn close(&mut self) {
        self.panel = Panel::Inspector;
        self.timeline.stop();
    }

    pub(super) fn sync(&mut self, doc: &UiDocument, cx: &mut App) {
        self.layouts.confirm = None;
        self.timeline.sync(doc, &self.inputs, cx);
    }

    fn text(&self, label: &str, cx: &App) -> String {
        self.inputs
            .get(label)
            .and_then(|input| input.read(cx).text())
            .unwrap_or_default()
            .trim()
            .into()
    }
}

fn fill(inputs: &HashMap<&str, Input>, label: &str, text: &str, cx: &mut App) {
    if let Some(field) = inputs.get(label) {
        field.update(cx, |view, cx| view.set_text(text, cx));
    }
}

fn row() -> Div {
    div().flex().items_center().flex_none().gap_1().flex_wrap()
}

impl Designer {
    fn hint(&self, text: impl Into<SharedString>) -> Div {
        div()
            .flex_none()
            .text_color(self.kit.c("textDim"))
            .child(text.into())
    }

    fn input(
        &mut self,
        label: &'static str,
        width: f64,
        control: Control,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        let kit = self.kit.clone();
        let input = self.author.inputs.entry(label).or_insert_with(|| {
            let input = cx.new(|cx| {
                let mut view = StitchControl::new(control.clone(), kit, window, cx);
                view.set_accessible_name(Some(label.into()), cx);
                view.size = Some((width, 28.));
                view
            });
            cx.subscribe(&input, move |this, field, event: &ControlEvent, cx| {
                if let ControlEvent::Selected(index) = event
                    && let Control::Combo(c) = &field.read(cx).control
                    && let Some(name) = c.model.get(*index).cloned()
                {
                    if label == layouts::SLOT_CONTENT {
                        this.author.layouts.content = name;
                        cx.notify();
                    } else {
                        this.pick_timeline(label, *index, name, cx);
                    }
                }
            })
            .detach();
            input
        });
        if let Control::Combo(next) = control
            && let Control::Combo(old) = &input.read(cx).control
            && (old.model != next.model || old.current_index != next.current_index)
        {
            input.update(cx, |v, cx| {
                v.control = Control::Combo(next);
                cx.notify();
            });
        }
        input.clone()
    }

    fn entry(
        &mut self,
        label: &'static str,
        width: f64,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        self.input(
            label,
            width,
            Control::Field(Field {
                enabled: true,
                placeholder_text: label.into(),
                text: initial.into(),
                font_size: Some(12.),
                ..Default::default()
            }),
            window,
            cx,
        )
    }

    fn choose(
        &mut self,
        label: &'static str,
        model: Vec<String>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        self.input(
            label,
            212.,
            Control::Combo(Combo {
                enabled: true,
                model,
                current_index: index,
                font_size: Some(12.),
                ..Default::default()
            }),
            window,
            cx,
        )
    }

    pub(super) fn author_header(&self, mut header: Div, cx: &Context<Self>) -> Div {
        for (name, panel) in [("Timeline", Panel::Timeline), ("Layouts", Panel::Layouts)] {
            header = header.child(
                self.action(name)
                    .when(self.author.panel == panel, |s| {
                        s.bg(self.kit.c("selection"))
                            .text_color(self.kit.c("accent"))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focus.focus(window, cx);
                        this.drag = None;
                        this.problem = None;
                        this.author.layouts.confirm = None;
                        let previous = this.author.panel;
                        this.author.close();
                        if previous != panel {
                            this.author.panel = panel;
                            this.author.sync(&this.document, cx);
                        }
                        cx.notify();
                    })),
            );
        }
        header
    }

    pub(super) fn author_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let id = match self.author.panel {
            Panel::Inspector => return None,
            Panel::Timeline => "timeline-controls",
            Panel::Layouts => "layout-controls",
        };
        let panel = div()
            .id(id)
            .flex()
            .flex_col()
            .flex_none()
            .w(px(232.))
            .p(px(10.))
            .gap_1p5()
            .text_size(px(12.))
            .list_scroll_y(window, cx)
            .bg(self.kit.c("panel"));
        Some(if self.author.panel == Panel::Timeline {
            self.timeline_controls(panel, window, cx)
        } else {
            self.layout_controls(panel, window, cx)
        })
    }

    fn tool_button(
        &self,
        label: &'static str,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Context<Self>) -> Result<(), String> + 'static,
    ) -> Stateful<Div> {
        self.action(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                this.problem = None;
                if let Err(message) = run(this, cx) {
                    this.problem = Some(message);
                }
                cx.notify();
            }))
    }
}
