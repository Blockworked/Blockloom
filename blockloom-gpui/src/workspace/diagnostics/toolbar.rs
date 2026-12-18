//! Display controls stay available while the scene tools give way to Play.
use super::{Editor, MODES, Page, View, available, tool};
use crate::{
    frame,
    game::{
        Game,
        viewport::{ASPECTS, Size, Sizing},
    },
};
use blockstitch_gpui::popups::{MenuEvent, StitchMenu};
use blockstitch_view::popups::MenuItem;
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    View(View),
    Aspect(Option<Size>),
    Resolution(Option<Size>),
}

impl Choice {
    fn name(self) -> &'static str {
        match self {
            Self::View(_) => "View",
            Self::Aspect(_) => "Aspect",
            Self::Resolution(_) => "Resolution",
        }
    }

    fn label(self) -> String {
        match self {
            Self::View(view) => MODES.iter().find(|(v, _)| *v == view).unwrap().1.into(),
            Self::Aspect(ratio) => ASPECTS.iter().find(|(_, r)| *r == ratio).unwrap().0.into(),
            Self::Resolution(Some((w, h))) => format!("{w} × {h}"),
            Self::Resolution(None) => "Free".into(),
        }
    }

    fn options(self, sizing: Sizing, three: bool) -> Vec<Self> {
        match self {
            Self::View(_) => MODES
                .iter()
                .filter(|(view, _)| available(*view, three))
                .map(|&(view, _)| Self::View(view))
                .collect(),
            Self::Aspect(_) => ASPECTS
                .iter()
                .map(|&(_, ratio)| Self::Aspect(ratio))
                .collect(),
            Self::Resolution(_) => sizing.resolutions().map(Self::Resolution).collect(),
        }
    }
}

impl Editor {
    fn choose_display(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if let Choice::View(view) = choice {
            let d = &mut self.workspace.scene.diagnostics;
            d.view = view;
            if view == View::BloomMip {
                d.open = true;
                d.page = Page::Rendering;
            }
            self.apply_scene(cx);
        } else if let Some(game) = &self.game {
            game.update(cx, |game, cx| {
                let sizing = &mut game.viewport.sizing;
                match choice {
                    Choice::Aspect(ratio) => *sizing = sizing.with_aspect(ratio),
                    Choice::Resolution(size) => sizing.fixed = size,
                    Choice::View(_) => unreachable!(),
                }
                cx.notify();
            });
        }
    }

    fn display_menu(
        &mut self,
        current: Choice,
        at: Point<Pixels>,
        start: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(game) = &self.game else { return };
        let choices = current.options(
            game.read(cx).viewport.sizing,
            self.state["project"]["world"]["mode"] == "ThreeD",
        );
        // StitchMenu doesn't scroll. Leave room for both page buttons on small screens.
        let height = f64::from(window.viewport_size().height) - 2. * frame::inset(window);
        let capacity = ((height - 12.) / 34.) as usize;
        let count = if choices.len() <= capacity {
            choices.len()
        } else {
            capacity.saturating_sub(2).max(1)
        };
        let mut items = vec![];
        if start > 0 {
            items.push(MenuItem {
                text: "Previous".into(),
                icon_name: "chevron-up".into(),
                enabled: true,
                ..Default::default()
            });
        }
        let first = items.len();
        for choice in choices.iter().skip(start).take(count) {
            items.push(MenuItem {
                text: choice.label(),
                icon_name: if *choice == current { "check" } else { "" }.into(),
                enabled: true,
                ..Default::default()
            });
        }
        if start + count < choices.len() {
            items.push(MenuItem {
                text: "More".into(),
                icon_name: "chevron-down".into(),
                enabled: true,
                ..Default::default()
            });
        }
        let menu = cx.new(|cx| {
            let mut menu = StitchMenu::new(self.kit.clone(), items, at, window, cx);
            menu.accessible_name = Some(current.name().into());
            menu.width = if matches!(current, Choice::Aspect(_)) {
                122.
            } else {
                166.
            };
            menu.highlighted = choices
                .iter()
                .skip(start)
                .take(count)
                .position(|c| *c == current)
                .map(|i| i + first);
            menu
        });
        cx.subscribe_in(
            &menu,
            window,
            move |this, source, event: &MenuEvent, window, cx| {
                if this.workspace.scene.diagnostics.menu.as_ref() != Some(source) {
                    return;
                }
                this.workspace.scene.diagnostics.menu = None;
                if let MenuEvent::Triggered(index) = *event {
                    if index < first || index >= first + count {
                        let page = if index < first {
                            start.saturating_sub(count)
                        } else {
                            start + count
                        };
                        this.display_menu(current, at, page, window, cx);
                    } else if let Some(&choice) = choices.get(start + index - first) {
                        this.choose_display(choice, cx);
                    }
                }
                if source.focus_handle(cx).is_focused(window)
                    && let Some(game) = &this.game
                {
                    game.read(cx).focus.clone().focus(window, cx);
                }
                cx.notify();
            },
        )
        .detach();
        self.workspace.scene.diagnostics.menu = Some(menu);
        cx.notify();
    }

    fn display_field(&self, choice: Choice, width: f32, stacked: bool, cx: &Context<Self>) -> Div {
        let kit = &self.kit;
        let accent = kit.c("accent");
        let anchor = Rc::new(Cell::new(Point::default()));
        let position = anchor.clone();
        div()
            .flex()
            .flex_none()
            .when(stacked, |s| s.flex_col())
            .when(!stacked, |s| s.items_center().gap(px(6.)))
            .child(div().text_color(kit.c("textDim")).child(choice.name()))
            .child(
                div()
                    .id(choice.name())
                    .role(Role::Button)
                    .aria_label(format!("{}, {}", choice.name(), choice.label()))
                    .tab_index(0)
                    .cursor_pointer()
                    .w(px(width))
                    .h(px(29.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_2()
                    .bg(kit.c("field"))
                    .border_1()
                    .border_color(kit.c("border"))
                    .rounded(px(5.))
                    .hover(move |s| s.border_color(accent))
                    .focus_visible(move |s| s.border_color(accent))
                    .child(div().min_w_0().truncate().child(choice.label()))
                    .child(frame::icon(kit, "chevron-down", 14., "textDim"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.display_menu(choice, anchor.get(), 0, window, cx);
                    })),
            )
            .on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.last() {
                    position.set(bounds.bottom_left());
                }
            })
    }

    pub(in crate::workspace) fn game_toolbar(
        &self,
        game: &Game,
        width: f64,
        cx: &Context<Self>,
    ) -> Div {
        let kit = &self.kit;
        let d = &self.workspace.scene.diagnostics;
        let three = self.state["project"]["world"]["mode"] == "ThreeD";
        let running = self.state["running"] == true;
        let sizing = game.viewport.sizing;
        let compact = width < 350.;
        let split = width < if three { 650. } else { 610. };
        let label_options = running && (width >= 845. || (split && width >= 450.));
        let show_size = if split {
            width >= if three { 425. } else { 380. }
        } else {
            width >= if three { 710. } else { 640. }
        };
        let panel = |label, icon, page| {
            tool(kit, label, icon, d.open && d.page == page, false).on_click(cx.listener(
                move |this, _, _, cx| {
                    let d = &mut this.workspace.scene.diagnostics;
                    d.open = !d.open || d.page != page;
                    d.page = page;
                    cx.notify();
                },
            ))
        };
        let mut tools = div()
            .flex()
            .items_center()
            .gap(px(3.))
            .child(self.display_field(
                Choice::View(d.view),
                if compact {
                    68.
                } else if width < 710. {
                    100.
                } else {
                    120.
                },
                false,
                cx,
            ));
        if three && width >= 280. {
            tools = tools.child(panel("Environment volumes", "layers", Page::Lighting));
        }
        tools = tools.child(panel("Physics debug", "box", Page::Physics));
        if three && !running && width >= 305. {
            tools = tools.child(
                tool(kit, "Path tracing", "sparkles", d.tracer.enabled, false).on_click(
                    cx.listener(|this, _, _, cx| {
                        let d = &mut this.workspace.scene.diagnostics;
                        d.tracer.enabled = !d.tracer.enabled;
                        d.open = true;
                        d.page = Page::Lighting;
                        this.apply_scene(cx);
                        cx.notify();
                    }),
                ),
            );
        }
        tools = tools.child(tool(kit, "Capture EXR", "camera", false, false).on_click(
            cx.listener(|this, _, _, cx| this.request("capture_exr", serde_json::json!({}), cx)),
        ));
        if running {
            tools = tools.child(self.view_options(label_options, cx));
        }
        let sizes = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .flex_none()
            .child(self.display_field(
                Choice::Aspect(sizing.aspect),
                if compact { 73. } else { 88. },
                compact,
                cx,
            ))
            .child(self.display_field(
                Choice::Resolution(sizing.fixed),
                if compact { 119. } else { 130. },
                compact,
                cx,
            ));
        let mut bar = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(px(10.))
            .px(px(6.))
            .py(px(4.))
            .text_size(px(12.))
            .text_color(kit.c("text"))
            .bg(kit.c("panel"))
            .border_b_1()
            .border_color(kit.c("borderSoft"));
        if let Some((w, h, percent)) = game.frame_info
            && show_size
        {
            let mut label = format!("{w} × {h}");
            if sizing.fixed.is_some()
                && percent < 100
                && (width >= 900. || (split && width >= 545.))
            {
                label.push_str(&format!("  (shown at {percent}%)"));
            } else if sizing.fixed.is_some() && percent < 100 && width >= 655. {
                label.push_str(&format!("  {percent}%"));
            }
            bar = bar.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_size(px(11.))
                    .text_color(kit.c("textDim"))
                    .child(label),
            );
        }
        bar = bar.child(tools);
        if split {
            return div().flex_none().child(bar).child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(px(6.))
                    .pb(px(4.))
                    .bg(kit.c("panel"))
                    .text_size(px(12.))
                    .text_color(kit.c("text"))
                    .child(sizes),
            );
        }
        bar.child(sizes)
    }
}
