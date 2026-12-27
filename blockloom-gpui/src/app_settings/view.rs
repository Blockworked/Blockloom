use super::*;
use blockstitch_gpui::list_scroll::ListScroll;

fn row() -> Div {
    div().flex().flex_none().items_center().gap_2()
}
fn title(text: &'static str) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(text)
}

impl Settings {
    fn note(&self, text: impl Into<SharedString>) -> Div {
        div()
            .w_full()
            .flex_none()
            .text_size(px(12.))
            .text_color(self.kit.c("textDim"))
            .child(text.into())
    }

    fn choice(&self, label: &'static str, active: bool) -> Stateful<Div> {
        frame::button(&self.kit, label, false)
            .h(px(31.))
            .when(active, |s| {
                s.bg(self.kit.c("selection"))
                    .text_color(self.kit.c("accent"))
                    .border_color(self.kit.c("accent"))
            })
    }

    fn general(&self, cx: &Context<Self>) -> Div {
        let mut modes = row();
        for (theme, label) in [
            (Appearance::System, "Match the system"),
            (Appearance::Light, "Light"),
            (Appearance::Dark, "Dark"),
        ] {
            modes = modes.child(
                self.choice(label, self.theme == theme)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.theme = theme;
                        cx.notify();
                    })),
            );
        }
        let details = "With this off, Blockloom asks before sending a report. Reports include the error, where it happened, your version and system, and recent problems from the run log.";
        div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .child(title("Appearance"))
            .child(modes)
            .child(self.note("The project library and editor use this theme."))
            .child(div().h(px(1.)).my_1().bg(self.kit.c("borderSoft")))
            .child(title("Crash reports"))
            .child(self.send_switch.clone())
            .child(self.note(details))
            .child(self.note("Games you build never send these reports."))
            .child(
                row().child(
                    frame::button(&self.kit, "Privacy policy", false)
                        .on_click(|_, _, cx| cx.open_url("https://blockworked.com/privacy")),
                ),
            )
    }

    fn android(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(title("Android tools"));
        let changed = self.current(cx) != self.saved;
        if !self.writing() {
            for (i, label) in ["SDK folder", "NDK folder"].into_iter().enumerate() {
                body = body.child(
                    row()
                        .child(div().w(px(82.)).child(label))
                        .child(self.paths[i].clone())
                        .child(
                            frame::button(
                                &self.kit,
                                if i == 0 { "Browse SDK" } else { "Browse NDK" },
                                false,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.browse(i, cx))),
                        ),
                );
            }
        }
        if let Some(job) = self.job {
            return body.child(self.note(job.progress()));
        }
        let mut tools = row().flex_wrap().child(
            frame::button(
                &self.kit,
                if changed {
                    "Save paths and check"
                } else {
                    "Check tools"
                },
                false,
            )
            .on_click(cx.listener(|this, _, _, cx| this.start(Job::Check, cx))),
        );
        if changed {
            let hint = "Leave a path empty to restore its default. Check the saved paths before installing packages.";
            return body.child(self.note(hint)).child(tools);
        }
        if let Some(status) = &self.status {
            if status.licenses_accepted {
                tools = tools.child(
                    frame::button(&self.kit, "Install or update SDK", false)
                        .on_click(cx.listener(|this, _, _, cx| this.start(Job::Install, cx))),
                );
            }
            tools = tools.child(
                frame::button(&self.kit, "Show licenses", false)
                    .on_click(cx.listener(|this, _, _, cx| this.start(Job::Licenses, cx))),
            );
            if !status.bundletool.ok {
                tools = tools.child(
                    frame::button(&self.kit, "Install bundletool", false)
                        .on_click(cx.listener(|this, _, _, cx| this.start(Job::Bundletool, cx))),
                );
            }
            if status.licenses_accepted && status.sdk.ok && !status.emulator.page_image {
                tools = tools.child(
                    frame::button(&self.kit, "Install 16 KB image", false)
                        .on_click(cx.listener(|this, _, _, cx| this.start(Job::PageImage, cx))),
                );
            }
            let hint = if status.licenses_accepted {
                "Installing the SDK downloads Android packages, including the emulator and system image."
            } else {
                "Review the Android SDK license before installing packages or exporting a game."
            };
            body = body.child(tools).child(self.note(hint));
            if let Some(players) = &status.players {
                body = body.child(self.note(players.detail.clone())).child(
                    row()
                        .child(
                            frame::button(
                                &self.kit,
                                if players.ok {
                                    "Reinstall Android players"
                                } else {
                                    "Install Android players"
                                },
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.start(Job::Players, cx))),
                        )
                        .child(
                            frame::button(&self.kit, "From ZIP…", false)
                                .on_click(cx.listener(|this, _, _, cx| this.browse_players(cx))),
                        ),
                );
            }
            if !self.result.is_empty() {
                body = body.child(self.note(self.result.clone()));
            }
            if !self.license.is_empty() {
                body = body.child(
                    div()
                        .id("sdk-license")
                        .h(px(148.))
                        .flex_none()
                        .list_scroll_y(window, cx)
                        .bg(self.kit.c("field"))
                        .p_2()
                        .rounded(px(6.))
                        .child(self.note(self.license.clone())),
                );
                if !status.licenses_accepted {
                    body = body.child(
                        row().child(
                            frame::button(&self.kit, "Accept licenses and install", false)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.start(Job::Accept, cx)),
                                ),
                        ),
                    );
                }
            }
            if status.licenses_accepted {
                body = body.child(self.note("SDK licenses accepted."));
            }
            body = body
                .child(self.note(format!("SDK   {}", status.sdk_path.display())))
                .child(self.note(format!("NDK   {}", status.ndk_path.display())));
            for (label, tool) in [
                ("JDK", &status.jdk),
                ("Google Play", &status.bundletool),
                ("SDK", &status.sdk),
                ("NDK", &status.ndk),
                ("Rust arm64", &status.rust_arm64),
                ("Rust emulator", &status.rust_emulator),
            ] {
                let tone = if tool.ok { "textDim" } else { "warning" };
                body = body.child(
                    row()
                        .w_full()
                        .border_t_1()
                        .border_color(self.kit.c("borderSoft"))
                        .pt_1()
                        .child(frame::icon(
                            &self.kit,
                            if tool.ok { "check" } else { "triangle-alert" },
                            14.,
                            tone,
                        ))
                        .child(div().flex_none().w(px(98.)).child(label))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.))
                                .text_color(self.kit.c(tone))
                                .child(tool.detail.clone()),
                        ),
                );
            }
            for (label, ready, note) in [
                ("Arm64", status.ready_arm64, &status.note_arm64),
                ("Emulator", status.ready_emulator, &status.note_emulator),
            ] {
                body = body.child(self.note(format!(
                    "{label}   {}",
                    if ready {
                        "Ready to build"
                    } else {
                        note.as_str()
                    }
                )));
            }
        } else {
            body = body.child(tools);
        }
        body
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut tabs = row();
        for (page, label) in [(Page::General, "General"), (Page::Android, "Android")] {
            tabs = tabs.child(self.choice(label, self.page == page).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.page = page;
                    if page == Page::Android
                        && this.status.is_none()
                        && this.saved == this.current(cx)
                    {
                        this.start(Job::Check, cx);
                    }
                    cx.notify();
                },
            )));
        }
        let page = match self.page {
            Page::General => self.general(cx),
            Page::Android => self.android(window, cx),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .text_size(px(13.))
            .child(tabs)
            .child(
                div()
                    .id(if self.page == Page::General {
                        "app-general"
                    } else {
                        "app-android"
                    })
                    .flex_1()
                    .min_h_0()
                    .list_scroll_y(window, cx)
                    .child(page),
            )
            .when(!self.error.is_empty(), |s| {
                s.child(
                    div()
                        .id("settings-error")
                        .max_h(px(80.))
                        .list_scroll_y(window, cx)
                        .text_size(px(12.))
                        .text_color(self.kit.c("danger"))
                        .child(self.error.clone()),
                )
            })
            .child(
                row()
                    .justify_end()
                    .when(self.writing(), |r| r.child("Installing…"))
                    .when(!self.writing(), |r| {
                        r.child(
                            frame::button(&self.kit, "Cancel", false)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Cancel))),
                        )
                        .child(
                            frame::button(&self.kit, "Save", true)
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(Action::Save))),
                        )
                    }),
            )
    }
}
