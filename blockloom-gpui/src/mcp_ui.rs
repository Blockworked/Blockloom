//! AI dialog: the built-in MCP server switch, access level, connected clients,
//! quick connect and the manual stdio config. Model calls stay in the client.

use crate::{Editor, backend::Command, frame};
use blockstitch_gpui::{
    controls::{ControlEvent, Kit, StitchControl},
    list_scroll::ListScroll,
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Control, Switch},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use serde_json::{Map, Value, json};
use std::{rc::Rc, sync::mpsc::Sender, time::Duration};

fn row() -> Div {
    div().flex().flex_none().items_center().gap_2()
}

fn title(text: &'static str) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(text)
}

type Input = Entity<StitchControl>;

pub struct Panel {
    kit: Rc<Kit>,
    commands: Sender<Command>,
    token: u64,
    pending: bool,
    status: Value,
    error: String,
    notice: String,
    pending_notice: Option<String>,
    enabled_switch: Input,
}

impl Panel {
    fn new(editor: &Editor, width: f64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kit = editor.kit.clone();
        let enabled_switch = cx.new(|cx| {
            let label = "Enable Blockloom as MCP server";
            let mut control = StitchControl::new(
                Control::Switch(Switch {
                    name: label.into(),
                    checked: false,
                    enabled: true,
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            control.size = Some((width, 30.));
            control.set_accessible_name(Some(label.into()), cx);
            control
        });
        cx.subscribe(&enabled_switch, |this, _, event: &ControlEvent, cx| {
            if let ControlEvent::Toggled(on) = event {
                this.notice.clear();
                this.pending_notice = Some(String::new());
                this.send("set", json!({"enabled": *on}), cx);
            }
        })
        .detach();
        Self {
            kit,
            commands: editor.commands.clone(),
            token: 0,
            pending: false,
            status: json!({}),
            error: String::new(),
            notice: String::new(),
            pending_notice: None,
            enabled_switch,
        }
    }

    pub(super) fn poll(&mut self, cx: &mut Context<Self>) {
        self.send("status", json!({}), cx);
        cx.spawn(async move |panel, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1200))
                    .await;
                let alive = panel.update(cx, |this, cx| {
                    if !this.pending {
                        this.send("status", json!({}), cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn send(&mut self, op: &str, args: Value, cx: &mut Context<Self>) {
        self.token = self.token.wrapping_add(1);
        let token = self.token;
        let mut payload = match args {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        payload.insert("token".into(), json!(token));
        payload.insert("op".into(), json!(op));
        self.pending = true;
        if self
            .commands
            .send(("_gpui_mcp", Value::Object(payload)))
            .is_err()
        {
            self.pending = false;
            self.error = "Editor stopped: reopen Blockloom.".into();
        }
        cx.notify();
    }

    pub(super) fn receive(
        &mut self,
        token: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if token != self.token {
            return;
        }
        self.pending = false;
        match result {
            Ok(status) => {
                self.error.clear();
                self.status = status;
                self.sync_switch(cx);
                if let Some(notice) = self.pending_notice.take() {
                    self.notice = notice;
                }
            }
            Err(error) => {
                self.pending_notice = None;
                self.error = error;
                self.sync_switch(cx);
            }
        }
        cx.notify();
    }

    fn sync_switch(&mut self, cx: &mut App) {
        let enabled = self.status["enabled"].as_bool().unwrap_or(false);
        self.enabled_switch.update(cx, |control, cx| {
            if let Control::Switch(switch) = &mut control.control
                && switch.checked != enabled
            {
                switch.checked = enabled;
                cx.notify();
            }
        });
    }

    fn set_access(&mut self, access: &'static str, cx: &mut Context<Self>) {
        self.notice.clear();
        self.pending_notice = Some(String::new());
        self.send("set", json!({"access": access}), cx);
    }

    fn toggle_quick(&mut self, client: &str, connect: bool, label: &str, cx: &mut Context<Self>) {
        self.error.clear();
        self.pending_notice = Some(format!(
            "{} {label}.",
            if connect { "Connected" } else { "Disconnected" }
        ));
        self.send(
            "quick_connect",
            json!({"client": client, "connect": connect}),
            cx,
        );
    }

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
}

fn quick_button(
    kit: &Kit,
    id: (&'static str, usize),
    label: &'static str,
    primary: bool,
) -> Stateful<Div> {
    let hover = kit.c(if primary { "accentHover" } else { "hover" });
    let accent = kit.c("accent");
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .flex_none()
        .h(px(34.))
        .px_3()
        .text_size(px(13.))
        .rounded(px(6.))
        .border_1()
        .border_color(kit.c(if primary { "accent" } else { "border" }))
        .bg(kit.c(if primary { "accent" } else { "panelRaised" }))
        .when(primary, |b| b.text_color(white()))
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .focus_visible(move |s| s.border_color(if primary { white() } else { accent }))
        .tab_index(0)
        .child(label)
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.status["enabled"].as_bool().unwrap_or(false);
        let access = self
            .status
            .get("access")
            .and_then(Value::as_str)
            .unwrap_or("edit")
            .to_string();
        let studio_id = self
            .status
            .get("studio_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let clients: Vec<Value> = self.status["clients"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let quick: Vec<Value> = self.status["quick_connect"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let bridge_found = self.status["bridge_found"].as_bool().unwrap_or(false);
        let bridge = self
            .status
            .get("bridge")
            .and_then(Value::as_str)
            .unwrap_or("blockloom-mcp")
            .to_string();
        let config_text =
            serde_json::to_string_pretty(&self.status["config"]).unwrap_or_else(|_| "{}".into());
        let command_text = self
            .status
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("blockloom-mcp")
            .to_string();
        let access_desc = match access.as_str() {
            "read" => "Clients can inspect the open project only.",
            "full" => "Clients can also open or create other projects on this machine.",
            _ => "Clients can read, edit, playtest and save the open project.",
        };

        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(title("Blockloom as MCP server"))
            .child(self.enabled_switch.clone())
            .child(self.note("Let an AI client you choose connect to this editor through MCP. The client runs the model; Blockloom sends it no API keys. Publishing and account changes are never available through MCP."));

        if enabled {
            let count = clients.len();
            let summary = if count == 0 {
                "No clients connected yet.".to_string()
            } else if count == 1 {
                "1 connected client.".to_string()
            } else {
                format!("{count} connected clients.")
            };
            body = body.child(
                row()
                    .child(frame::icon(&self.kit, "check", 14., "accent"))
                    .child(div().child(summary)),
            );
            if !studio_id.is_empty() {
                body = body.child(self.note(format!("Studio id: {studio_id}")));
            }
            for client in &clients {
                let name = client["name"].as_str().unwrap_or("client");
                let version = client["version"].as_str().unwrap_or("");
                let label = if version.is_empty() {
                    name.to_string()
                } else {
                    format!("{name} {version}")
                };
                body = body.child(self.note(format!("Connected: {label}")));
            }
        } else {
            body = body.child(self.note("Off. Turn it on to let an AI client connect to this editor. Nothing listens while it is off."));
        }

        let mut access_row = row().flex_wrap();
        for (key, label) in [
            ("read", "Read-only"),
            ("edit", "Edit & playtest"),
            ("full", "Full local access"),
        ] {
            access_row = access_row.child(
                self.choice(label, access == key)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_access(key, cx))),
            );
        }
        body = body
            .child(div().h(px(1.)).my_1().bg(self.kit.c("borderSoft")))
            .child(title("Access"))
            .child(access_row)
            .child(self.note(access_desc))
            .child(self.note("Read-only is safest for clients you only want to inspect with. Full local access lets a client switch projects."));

        body = body
            .child(div().h(px(1.)).my_1().bg(self.kit.c("borderSoft")))
            .child(title("Quick connect"))
            .child(self.note("Add Blockloom to a supported client's config, then restart the client. Connect only clients you trust."));
        if !bridge_found {
            body = body.child(
                div()
                    .w_full()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(self.kit.c("warning"))
                    .child(format!(
                        "blockloom-mcp isn't built or installed beside the editor yet ({bridge}): run `cargo build -p blockloom-app --bin blockloom-mcp` or reinstall Blockloom."
                    )),
            );
        }
        for (index, row_value) in quick.into_iter().enumerate() {
            let id = row_value["id"].as_str().unwrap_or_default().to_string();
            let label = row_value["label"].as_str().unwrap_or_default().to_string();
            let configured = row_value["configured"].as_bool().unwrap_or(false);
            let detected = row_value["detected"].as_bool().unwrap_or(false);
            let id_for_click = id.clone();
            let label_for_click = label.clone();
            let connect = !configured;
            let button = if connect {
                quick_button(&self.kit, ("quick-connect", index), "Connect", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.toggle_quick(&id_for_click, connect, &label_for_click, cx);
                    }),
                )
            } else {
                quick_button(&self.kit, ("quick-disconnect", index), "Disconnect", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.toggle_quick(&id_for_click, connect, &label_for_click, cx);
                    }),
                )
            };
            let state_text = if configured {
                "Connected in your client config"
            } else if detected {
                "Detected"
            } else {
                "Not found in the usual location"
            };
            body = body.child(
                row()
                    .w_full()
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(124.))
                            .truncate()
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(self.kit.c("textDim"))
                            .child(state_text.to_string()),
                    )
                    .child(div().flex_none().child(button)),
            );
        }

        let config_for_click = config_text.clone();
        let command_for_click = command_text.clone();
        body = body
            .child(div().h(px(1.)).my_1().bg(self.kit.c("borderSoft")))
            .child(title("Manual setup"))
            .child(self.note("Use this JSON in any MCP client that supports stdio servers, or point the client at the command directly."))
            .child(
                div()
                    .id("mcp-config")
                    .w_full()
                    .max_h(px(130.))
                    .flex_none()
                    .list_scroll_y(window, cx)
                    .bg(self.kit.c("field"))
                    .p_2()
                    .rounded(px(6.))
                    .text_size(px(11.))
                    .child(config_text),
            )
            .child(
                row()
                    .child(
                        frame::button(&self.kit, "Copy config", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    config_for_click.clone(),
                                ));
                                this.notice = "Copied the MCP config.".into();
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        frame::button(&self.kit, "Copy command", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    command_for_click.clone(),
                                ));
                                this.notice = "Copied the bridge command.".into();
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(self.note("MCP clients can read and change the open project. Only connect clients you trust; keep a backup or use Git for work you cannot lose."));

        if !self.notice.is_empty() {
            body = body.child(self.note(self.notice.clone()));
        }
        if !self.error.is_empty() {
            body = body.child(
                div()
                    .w_full()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(self.kit.c("danger"))
                    .child(self.error.clone()),
            );
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .text_size(px(13.))
            .child(
                div()
                    .id("mcp-panel")
                    .flex_1()
                    .min_h_0()
                    .list_scroll_y(window, cx)
                    .child(body),
            )
    }
}

impl Editor {
    pub fn open_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let inset = frame::inset(window) * 2.;
        let width = (f64::from(window.viewport_size().width) - inset - 32.).clamp(360., 620.);
        let height = (f64::from(window.viewport_size().height) - inset - 132.).clamp(240., 520.);
        let body = cx.new(|cx| {
            let mut panel = Panel::new(self, width - 44., window, cx);
            panel.poll(cx);
            panel
        });
        let spec = Dialog {
            title: "AI · MCP server".into(),
            width,
            content_height: height,
            buttons: vec![("Done".into(), true)],
            show_close: true,
        };
        let view =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx));
        self.show_dialog(view, crate::dialogs::Content::Mcp(body), window, cx);
    }
}
