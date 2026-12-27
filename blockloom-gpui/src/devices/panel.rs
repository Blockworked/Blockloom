use super::Work;
use crate::{Editor, sidebar::icon};
use blockstitch_gpui::controls::{ControlEvent, StitchControl};
use blockstitch_gpui::list_scroll::ListScroll;
use blockstitch_view::controls::{Control, Field};
use gpui::{prelude::*, *};
use serde_json::json;

pub(super) struct Form {
    original: Option<String>,
    field: Entity<StitchControl>,
    deleting: bool,
    page_16k: bool,
}

impl Editor {
    fn edit_avd(&mut self, original: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut f = StitchControl::new(
                Control::Field(Field {
                    text: original.clone().unwrap_or_default(),
                    placeholder_text: "Device name".into(),
                    enabled: true,
                    ..Default::default()
                }),
                self.kit.clone(),
                window,
                cx,
            );
            f.size = Some((224., 34.));
            f.set_accessible_name(Some("Virtual device name".into()), cx);
            f
        });
        cx.subscribe(&field, |this, _, event: &ControlEvent, cx| {
            if matches!(event, ControlEvent::Accepted)
                && this.devices.form.as_ref().is_some_and(|f| !f.deleting)
            {
                this.submit_avd(cx);
            }
            cx.notify();
        })
        .detach();
        window.focus(&field.read(cx).focus_handle(cx), cx);
        self.devices.form = Some(Form {
            field,
            original,
            deleting: false,
            page_16k: self
                .devices
                .emulator
                .as_ref()
                .is_some_and(|s| s.page_image && !s.default_image),
        });
        self.devices.error.clear();
        cx.notify();
    }

    fn submit_avd(&mut self, cx: &mut Context<Self>) {
        let d = &mut self.devices;
        let Some(form) = &d.form else { return };
        if d.pending.is_some() || d.locked() {
            return;
        }
        let text = form.field.read(cx).text().unwrap_or_default();
        let name = text.trim();
        let (cmd, args) = match &form.original {
            Some(old) if form.deleting => ("android_delete_avd", json!({"name":old})),
            Some(old) if !name.is_empty() && old != name => {
                ("android_rename_avd", json!({"name":old,"newName":name}))
            }
            None if !name.is_empty() => (
                "android_create_avd",
                json!({"name":name,"page16k":form.page_16k}),
            ),
            _ => return,
        };
        d.error.clear();
        d.request(&self.commands, Work::Manage, cmd, args);
        cx.notify();
    }

    fn device_button(
        &self,
        label: &'static str,
        enabled: bool,
        primary: bool,
        cx: &Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.library_button(label, primary)
            .role(Role::Button)
            .aria_label(label)
            .px_2()
            .h(px(30.))
            .when(!enabled, |b| {
                b.opacity(0.48).tab_stop(false).cursor_default()
            })
            .when(enabled, |b| {
                b.on_click(cx.listener(move |this, _, w, cx| {
                    run(this, w, cx);
                    cx.notify();
                }))
            })
    }

    fn emulator_panel(&self, cx: &Context<Self>) -> Div {
        let d = &self.devices;
        let kit = &self.kit;
        let available = d.pending.is_none() && !d.locked();
        let mut column = div().flex().flex_col().gap_2().flex_none();
        let Some(status) = &d.emulator else {
            return column;
        };
        column = column.child(
            div()
                .flex()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Emulators"),
                )
                .when(status.available && d.form.is_none(), |r| {
                    r.child(
                        self.device_button("Create", available, false, cx, |this, w, cx| {
                            this.edit_avd(None, w, cx)
                        }),
                    )
                }),
        );
        if !status.available {
            return column.child(
                div()
                    .text_color(kit.c("textDim"))
                    .child(status.detail.clone()),
            );
        }
        if let Some(form) = &d.form {
            if form.original.is_none() && status.page_image {
                let mut images = div().flex().gap_2().flex_wrap();
                for (label, page) in [("Android 15", false), ("16 (16 KB pages)", true)] {
                    images = images.child(self.device_button(
                        label,
                        available && (page || status.default_image),
                        page == form.page_16k,
                        cx,
                        move |this, _, _| {
                            if let Some(form) = &mut this.devices.form {
                                form.page_16k = page;
                            }
                        },
                    ));
                }
                column = column.child(images);
            }
            let label = if form.deleting {
                "Delete"
            } else if form.original.is_some() {
                "Rename"
            } else {
                "Create"
            };
            let name = form.field.read(cx).text().unwrap_or_default();
            let valid = form.deleting
                || (!name.trim().is_empty() && form.original.as_deref() != Some(name.trim()));
            let content = if form.deleting {
                div().child(format!(
                    "Delete {} and all its saved data?",
                    form.original.as_deref().unwrap_or_default()
                ))
            } else {
                div().child(form.field.clone())
            };
            return column.child(content).child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        self.device_button("Cancel", available, false, cx, |this, w, cx| {
                            this.devices.form = None;
                            this.devices.error.clear();
                            this.focus.focus(w, cx);
                        }),
                    )
                    .when(!form.deleting && form.original.is_some(), |r| {
                        r.child(
                            self.device_button("Delete", available, false, cx, |this, _, _| {
                                if let Some(form) = &mut this.devices.form {
                                    form.deleting = true;
                                }
                            })
                            .text_color(kit.c("danger")),
                        )
                    })
                    .child(
                        self.device_button(
                            label,
                            available && valid,
                            !form.deleting,
                            cx,
                            |this, _, cx| this.submit_avd(cx),
                        )
                        .when(form.deleting, |b| b.text_color(kit.c("danger"))),
                    ),
            );
        }
        if let Some(a) = &status.acceleration
            && !a.ok
        {
            column = column.child(
                div()
                    .text_color(kit.c("warning"))
                    .child(format!("Slow emulation. {}", a.detail)),
            );
        }
        column = column
            .child(div().text_color(kit.c("textDim")).child("Launch mode"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        self.device_button(
                            "Embedded",
                            !d.locked(),
                            !d.windowed,
                            cx,
                            |this, _, _| this.devices.windowed = false,
                        )
                        .flex_1(),
                    )
                    .child(
                        self.device_button("Window", !d.locked(), d.windowed, cx, |this, _, _| {
                            this.devices.windowed = true
                        })
                        .flex_1(),
                    ),
            );
        if status.avds.is_empty() {
            column = column.child(
                div()
                    .text_color(kit.c("textDim"))
                    .child("No virtual devices"),
            );
        }
        for (i, avd) in status.avds.iter().enumerate() {
            let running = !avd.serial.is_empty();
            let starting = d.boot.as_ref().is_some_and(|(name, _)| name == &avd.name);
            let state = if running {
                if avd.booted { "Running" } else { "Booting…" }
            } else if starting {
                "Starting…"
            } else if !avd.failure.is_empty() {
                "Stopped unexpectedly"
            } else {
                "Stopped"
            };
            let name = avd.name.clone();
            let edit = name.clone();
            let serial = avd.serial.clone();
            let can_act = available
                && if running {
                    serial.starts_with("emulator-")
                } else {
                    d.boot.is_none()
                };
            column = column.child(
                div()
                    .id(("avd", i))
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(name.clone()))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(kit.c("textDim"))
                                    .child(state),
                            ),
                    )
                    .child(self.device_button(
                        if running { "Stop" } else { "Start" },
                        can_act,
                        false,
                        cx,
                        move |this, _, _| {
                            let d = &mut this.devices;
                            d.error.clear();
                            if running {
                                d.request(
                                    &this.commands,
                                    Work::Stop,
                                    "android_stop_emulator",
                                    json!({"serial":serial}),
                                );
                            } else {
                                d.request(
                                    &this.commands,
                                    Work::Start(name.clone()),
                                    "android_start_emulator",
                                    json!({"avd":name,"headless":!d.windowed,"waitSecs":0}),
                                );
                            }
                        },
                    ))
                    .when(!running && !starting, |r| {
                        r.child(self.device_button(
                            "Edit",
                            available,
                            false,
                            cx,
                            move |this, w, cx| this.edit_avd(Some(edit.clone()), w, cx),
                        ))
                    }),
            );
        }
        column
    }

    fn device_sidebar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let d = &self.devices;
        let kit = &self.kit;
        let muted = kit.c("textDim");
        let raised = kit.c("panelRaised");
        let accent = kit.c("accent");
        let unlocked = !d.locked() && d.form.is_none();
        let divider = || div().w_full().flex_none().h(px(1.)).bg(kit.c("borderSoft"));
        let mut body = div().w_full().flex().flex_col().gap_3().p_4().child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(15.))
                        .child("Android devices"),
                )
                .when(d.scanned, |r| {
                    r.child(self.device_button(
                        "Refresh",
                        unlocked && d.pending.is_none(),
                        false,
                        cx,
                        |this, _, _| this.devices.scan(&this.commands),
                    ))
                }),
        );
        if !d.scanned {
            body = body
                .child(div().text_color(muted).child(
                    "Connect a phone with USB debugging enabled or use an Android emulator.",
                ))
                .child(
                    self.device_button("Find devices", true, true, cx, |this, _, _| {
                        this.devices.scan(&this.commands)
                    }),
                );
        } else if !d.scan_error.is_empty() {
            body = body.child(
                div()
                    .text_color(kit.c("warning"))
                    .child(d.scan_error.clone()),
            );
        } else if d.devices.is_empty() {
            body = body.child(div().text_color(muted).child(if d.emulator.is_none() {
                "Finding devices…"
            } else {
                "No devices connected"
            }));
        }
        for (i, device) in d.devices.iter().enumerate() {
            let serial = device.serial.clone();
            let selected = serial == d.serial;
            let status = match device.state.as_str() {
                "device" if d.booting(device) => "Emulator booting…",
                "device" if device.emulator => "Emulator connected",
                "device" => "Phone connected",
                "unauthorized" => "Authorize USB debugging on phone",
                other => other,
            };
            body = body.child(
                div()
                    .id(("android", i))
                    .role(Role::Button)
                    .aria_label(serial.clone())
                    .flex()
                    .items_center()
                    .flex_none()
                    .p_2()
                    .gap_2()
                    .rounded(px(6.))
                    .when(selected, |r| r.bg(raised).border_l_2().border_color(accent))
                    .child(icon(
                        kit,
                        if device.emulator {
                            "monitor"
                        } else {
                            "plug-zap"
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(serial.clone()))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(if device.state == "device" {
                                        muted
                                    } else {
                                        kit.c("warning")
                                    })
                                    .child(status.to_owned()),
                            ),
                    )
                    .when(selected, |r| r.child(icon(kit, "check")))
                    .when(unlocked, |r| {
                        r.cursor_pointer()
                            .hover(move |s| s.bg(raised))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.devices.select(serial.clone());
                                cx.notify();
                            }))
                    }),
            );
        }
        body = body.child(divider()).child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child("Deploy project"),
        );
        if let Some(job) = &d.build {
            body = body.child(self.device_button(
                if job.cancel {
                    "Cancelling"
                } else {
                    "Cancel deployment"
                },
                !job.cancel,
                false,
                cx,
                |this, _, _| {
                    if let Some(job) = &mut this.devices.build {
                        job.cancel = true;
                    }
                    this.devices.tick(&this.commands);
                },
            ));
        } else {
            let target = match d.selected() {
                Some(device) if d.booting(device) => "Emulator is booting…".to_string(),
                Some(device) if d.ready() => device.build_detail(),
                _ => "Select a connected device".to_string(),
            };
            body = body
                .child(div().text_color(muted).child(target))
                .child(self.device_button(
                    "Build and run",
                    unlocked
                        && d.pending.is_none()
                        && d.ready()
                        && d.selected().is_some_and(|d| d.build_target().is_ok()),
                    true,
                    cx,
                    |this, _, _| this.devices.deploy(&this.state, &this.commands),
                ));
        }
        if !d.message.is_empty() {
            body = body.child(div().text_color(muted).child(d.message.clone()));
        }
        body = body.child(divider()).child(self.emulator_panel(cx));
        if !d.error.is_empty() {
            body = body.child(div().text_color(kit.c("danger")).child(d.error.clone()));
        }
        div()
            .id("device-list")
            .w(px(286.))
            .flex_none()
            .h_full()
            .list_scroll_y(window, cx)
            .border_r_1()
            .border_color(kit.c("borderSoft"))
            .bg(kit.c("panel"))
            .child(body)
    }

    pub(crate) fn devices_view(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let d = &self.devices;
        let kit = &self.kit;
        let muted = kit.c("textDim");
        let mut screen = div().flex_1().min_w_0().h_full().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .flex_none()
                .gap_2()
                .p_3()
                .border_b_1()
                .border_color(kit.c("borderSoft"))
                .child(icon(kit, "monitor"))
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Device screen"),
                )
                .when(d.watching, |r| {
                    r.child(
                        self.device_button("Pause screen", true, false, cx, |this, _, _| {
                            this.devices.watching = false
                        }),
                    )
                }),
        );
        let mut viewport = div()
            .flex_1()
            .min_h_0()
            .p_4()
            .overflow_hidden()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3();
        if let Some(mirror) = &d.mirror {
            viewport = viewport.child(mirror.clone());
        } else {
            let description = if d.locked() {
                "Preview paused"
            } else if d.serial.is_empty() {
                "No device selected"
            } else if !d.ready() {
                "Device unavailable"
            } else {
                "Preview paused"
            };
            viewport = viewport
                .child(icon(kit, "monitor"))
                .child(description)
                .when(d.ready() && !d.locked(), |v| {
                    v.child(
                        self.device_button("Show screen", true, false, cx, |this, _, _| {
                            this.devices.watching = true
                        }),
                    )
                });
        }
        screen = screen.child(viewport);
        if d.mirror.is_some() {
            let mut nav = div().flex().flex_none().p_2().gap_2().justify_center();
            for (label, key) in [
                ("Back", "back"),
                ("Home", "home"),
                ("Recent apps", "recents"),
            ] {
                nav = nav.child(
                    self.device_button(label, true, false, cx, move |this, _, cx| {
                        if let Some(mirror) = &this.devices.mirror {
                            mirror.read(cx).key(key);
                        }
                    }),
                );
            }
            screen = screen.child(nav);
        }
        if d.log_device.is_some() {
            screen = screen
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_none()
                        .p_2()
                        .border_t_1()
                        .border_color(kit.c("borderSoft"))
                        .child(div().flex_1().text_color(muted).child("Device log"))
                        .child(self.device_button(
                            if d.logging { "Pause" } else { "Resume" },
                            !d.locked() && d.ready(),
                            false,
                            cx,
                            |this, _, _| {
                                this.devices.logging = !this.devices.logging;
                                this.devices.last_log = None;
                            },
                        ))
                        .child(self.device_button("Clear", true, false, cx, |this, _, _| {
                            this.devices.lines.clear()
                        })),
                )
                .child(
                    div()
                        .id("device-log")
                        .tracked_list_scroll(window, cx, 1., Some(d.log_scroll.clone()))
                        .h(px(136.))
                        .px_3()
                        .text_size(px(11.))
                        .text_color(muted)
                        .font_family("monospace")
                        .child(if d.lines.is_empty() {
                            "No device output".to_string()
                        } else {
                            d.lines.join("\n")
                        }),
                );
        }
        div()
            .size_full()
            .flex()
            .text_size(px(13.))
            .text_color(kit.c("text"))
            .bg(kit.c("window"))
            .child(self.device_sidebar(window, cx))
            .child(screen)
            .into_any_element()
    }
}
