//! Ask about the exact files shown in the library. A later report gets its own choice.
use super::{Editor, crash, frame};
use blockstitch_gpui::list_scroll::ListScroll;
use gpui::{prelude::*, *};
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct Reports {
    checked: bool,
    busy: bool,
    paths: Vec<PathBuf>,
    error: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Choice {
    Once,
    Always,
    Discard,
}

pub(super) fn process(choice: Choice, paths: &[PathBuf]) -> Result<(), String> {
    if choice == Choice::Discard {
        return crash::discard(paths);
    }
    if choice == Choice::Always {
        crash::set_settings(&crash::Settings { send: true })?;
    }
    for path in paths {
        crash::send(path)?;
    }
    Ok(())
}

impl Editor {
    pub(crate) fn check_reports(&mut self, cx: &mut Context<Self>) {
        if self.reports.checked {
            return;
        }
        self.reports.checked = true;
        self.reports.busy = true;
        let task = cx.background_spawn(async {
            let paths = crash::pending()
                .into_iter()
                .map(|p| PathBuf::from(p.path))
                .collect::<Vec<_>>();
            let send = !paths.is_empty() && crash::settings().send;
            (paths, send)
        });
        cx.spawn(async move |editor, cx| {
            let (paths, send) = task.await;
            let _ = editor.update(cx, |this, cx| {
                this.reports.paths = paths;
                this.reports.busy = false;
                if send {
                    this.report_choice(Choice::Once, cx);
                }
                if !this.reports.paths.is_empty() {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn report_choice(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if self.reports.busy || self.reports.paths.is_empty() {
            return;
        }
        self.reports.busy = true;
        self.reports.error = None;
        let mut paths = self.reports.paths.clone();
        let task = cx.background_spawn(async move {
            let result = process(choice, &paths);
            paths.retain(|p| p.exists());
            (paths, result.err())
        });
        cx.spawn(async move |editor, cx| {
            let (paths, error) = task.await;
            let _ = editor.update(cx, |this, cx| {
                this.reports.paths = paths;
                this.reports.error = error;
                this.reports.busy = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn crash_notice(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.reports.paths.len();
        if count == 0 {
            return None;
        }
        let kit = &self.kit;
        let mut buttons = div().flex().gap_2().flex_wrap();
        if self.reports.busy {
            buttons = buttons.child("Updating reports…");
        } else {
            for (label, choice) in [
                ("Send", Choice::Once),
                ("Always send", Choice::Always),
                ("Don’t send", Choice::Discard),
            ] {
                buttons =
                    buttons.child(frame::button(kit, label, choice == Choice::Once).on_click(
                        cx.listener(move |this, _, _, cx| this.report_choice(choice, cx)),
                    ));
            }
            buttons = buttons.child(
                frame::button(kit, "Privacy policy", false)
                    .on_click(|_, _, cx| cx.open_url("https://blockworked.com/privacy")),
            );
        }
        let question = format!(
            "Blockloom stopped unexpectedly. Send {count} crash report{} to Blockworked?",
            if count == 1 { "" } else { "s" }
        );
        let details = "Reports include the error, version, system and recent problems from the run log. Choosing Don’t send deletes the waiting reports.";
        Some(
            div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(8.))
                .border_1()
                .border_color(kit.c("borderSoft"))
                .bg(kit.c("panelRaised"))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(question))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(kit.c("textDim"))
                        .child(details),
                )
                .when_some(self.reports.error.as_ref(), |s, e| {
                    s.child(
                        div()
                            .id("crash-error")
                            .max_h(px(52.))
                            .list_scroll_y(window, cx)
                            .text_color(kit.c("danger"))
                            .child(e.clone()),
                    )
                })
                .child(buttons),
        )
    }
}
