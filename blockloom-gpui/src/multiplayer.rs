//! Set up players while stopped and manage a session while playing.
use crate::{Editor, backend::Command, dialogs::Content, frame};
use blockloom_core::multiplayer::players::{self, Seat};
use blockloom_protocol::LanSessionStatus;
use blockstitch_gpui::{
    controls::{Kit, StitchControl},
    list_scroll::ListScroll,
    popups::StitchDialog,
};
use blockstitch_view::{
    controls::{Control, Field},
    popups::Dialog,
};
use gpui::{prelude::*, *};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    rc::Rc,
    sync::mpsc::Sender,
};

pub(super) struct Panel {
    kit: Rc<Kit>,
    commands: Sender<Command>,
    address: Entity<StitchControl>,
    announce: bool,
    setup: Option<Result<Vec<Seat>, String>>,
    session: LanSessionStatus,
    pasted: Option<(SocketAddr, String)>,
    note: String,
}

fn setup(state: &Value) -> Option<Result<Vec<Seat>, String>> {
    if state["running"] == true {
        return None;
    }
    Some(scene_players(&state["project"]))
}

fn scene_players(project: &Value) -> Result<Vec<Seat>, String> {
    use blockloom_core::{
        input::InputConfig, multiplayer::MultiplayerSettings, physics::motor::CharacterMotorSpec,
    };
    let settings = project
        .get("multiplayer")
        .map(MultiplayerSettings::deserialize)
        .transpose()
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    let input =
        InputConfig::deserialize(&project["settings"]["input"]).map_err(|e| e.to_string())?;
    // The frontend keeps active actors at the top level. Other scenes are summaries.
    let mut motors = Vec::new();
    for actor in project["actors"].as_array().into_iter().flatten() {
        if let Some(component) = actor["components"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["component"] == "CharacterMotor")
        {
            let motor =
                CharacterMotorSpec::deserialize(&component["motor"]).map_err(|e| e.to_string())?;
            motors.push((actor["name"].as_str().unwrap_or_default(), motor));
        }
    }
    players::seats(&settings, &input, motors)
}

fn snapshot(state: &Value) -> LanSessionStatus {
    if state["running"] == true {
        serde_json::from_value(state["lan_session"].clone()).unwrap_or_default()
    } else {
        LanSessionStatus::default()
    }
}

fn endpoint(text: &str, host: bool) -> Option<SocketAddr> {
    let address = text.trim().parse::<SocketAddr>().ok()?;
    let ip = address.ip().to_canonical();
    (!ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip,IpAddr::V4(ip) if ip.is_broadcast())
        && (host || address.port() != 0))
        .then_some(address)
}

fn preview(text: &str) -> Option<(SocketAddr, String)> {
    let text = text.trim();
    if text.len() > 512 {
        return None;
    }
    let (scheme, body) = text.split_once('|')?;
    let count = match scheme {
        "blockloom-host/1" => 2,
        "blockloom-lan/1" => 3,
        "blockloom-relay/1" => 5,
        _ => return None,
    };
    let mut fields = body.split('|');
    let addr = endpoint(fields.next()?, false)?;
    for _ in 0..count {
        let hex = fields.next()?;
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
    }
    fields.next().is_none().then(|| (addr, text.to_owned()))
}

impl Panel {
    fn new(editor: &Editor, width: f64, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kit = editor.kit.clone();
        let project = &editor.state["project"]["multiplayer"];
        let port = project["port"].as_u64().unwrap_or(7777) as u16;
        let ip = blockloom_app::lan_address().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        let address = cx.new(|cx| {
            let mut field = StitchControl::new(
                Control::Field(Field {
                    enabled: true,
                    text: SocketAddr::new(ip, port).to_string(),
                    ..Default::default()
                }),
                kit.clone(),
                window,
                cx,
            );
            field.size = Some((width, 34.));
            field.set_accessible_name(Some("Host address and port".into()), cx);
            field
        });
        Self {
            kit,
            commands: editor.commands.clone(),
            address,
            announce: project["announce"] == true,
            setup: setup(&editor.state),
            session: snapshot(&editor.state),
            pasted: None,
            note: String::new(),
        }
    }

    pub(super) fn sync(&mut self, state: &Value, cx: &mut Context<Self>) {
        let next = snapshot(state);
        let setup = setup(state);
        if self.session != next || self.setup != setup {
            self.setup = setup;
            self.session = next;
            self.pasted = None;
            self.note.clear();
            cx.notify();
        }
    }

    fn send(&mut self, command: &'static str, args: Value, cx: &mut Context<Self>) {
        self.pasted = None;
        self.note.clear();
        if self.commands.send((command, args)).is_err() {
            self.note = "Editor stopped. Reopen Blockloom.".into();
        }
        cx.notify();
    }

    fn host(&mut self, cx: &mut Context<Self>) {
        let text = self.address.read(cx).text().unwrap_or_default();
        if let Some(bind) = endpoint(&text, true) {
            self.send(
                "open_lan",
                json!({"bind":bind,"max_guests":self.session.max_guests}),
                cx,
            );
        } else {
            self.note = "Enter a specific address and port, such as 192.168.1.5:7777.".into();
            cx.notify();
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        self.pasted = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .and_then(|text| preview(&text));
        self.note = if self.pasted.is_some() {
            String::new()
        } else {
            "Copy an invite from the host or a host pass from your relay operator.".into()
        };
        cx.notify();
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kit = &self.kit;
        let text = |s: String| div().flex_none().text_color(kit.c("textDim")).child(s);
        let heading = |s: String| div().flex_none().font_weight(FontWeight::SEMIBOLD).child(s);
        let row = || div().flex().flex_none().flex_wrap().items_center().gap_2();
        let mut body = div()
            .flex()
            .flex_none()
            .flex_col()
            .gap_2()
            .text_size(px(14.))
            .pr_2();
        let session = &self.session;
        if let Some(setup) = &self.setup {
            body = body.child(heading("Players in this scene".into()));
            match setup {
                Err(error) => body = body.child(text(error.clone())),
                Ok(seats) => {
                    let missing: usize = seats.iter().map(|s| s.missing).sum();
                    let can_add = seats.first().is_some_and(|s| s.motors.len() == 1);
                    let help = if !can_add {
                        "Give one actor a Player 1 motor to create guests from it, or use blocks to handle each player's actions."
                    } else if seats.iter().skip(1).any(|s| s.motors.is_empty()) {
                        "New guests copy Player 1's look and movement. Each gets separate actions and blocks for joining and leaving. Move each actor to a safe starting position."
                    } else {
                        "Each player has a motor. Check their starting positions and test the game with another player."
                    };
                    body = body.child(text(help.into()));
                    if missing > 0 {
                        body = body.child(
                            row()
                                .child(frame::button(kit, "Add missing actions", false).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.send("add_guest_actions", json!({}), cx)
                                    }),
                                ))
                                .child(text(format!("{missing} missing"))),
                        );
                    }
                    let number_cell = |label: String| div().w(px(64.)).flex_none().child(label);
                    body = body.child(
                        row()
                            .text_color(kit.c("textDim"))
                            .child(number_cell("Player".into()))
                            .child("Actor"),
                    );
                    for seat in seats {
                        let number = seat.player;
                        let name = if seat.motors.is_empty() {
                            "No motor".to_owned()
                        } else {
                            seat.motors.join(", ")
                        };
                        let mut entry = row()
                            .child(number_cell(number.to_string()))
                            .child(div().flex_1().min_w_0().truncate().child(name));
                        if can_add && number > 1 && seat.motors.is_empty() {
                            entry = entry.child(
                                frame::action_button(
                                    kit,
                                    format!("guest-{number}"),
                                    "Add player",
                                    false,
                                    true,
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.send("add_guest_player", json!({"player":number}), cx)
                                    },
                                )),
                            );
                        }
                        body = body.child(entry);
                    }
                    body = body.child(text(
                        "To host or join, press Play and open Multiplayer again.".into(),
                    ));
                }
            }
        } else if !session.enabled {
            body = body.child(text(
                "Enable LAN multiplayer in Project settings and press Play again.".into(),
            ));
        } else if let Some(player) = session.guest_player {
            body = body
                .child(heading(if player == 0 {
                    "Joining game…".into()
                } else {
                    format!("Playing as Player {player}")
                }))
                .child(text("Leaving starts your own game again.".into()))
                .child(
                    row().child(frame::button(kit, "Leave game", false).on_click(
                        cx.listener(|this, _, _, cx| this.send("leave_lan", json!({}), cx)),
                    )),
                );
        } else if session.open && session.invite.is_none() {
            body = body
                .child(heading("Connecting to the relay…".into()))
                .child(row().child(frame::button(kit, "Cancel", false).on_click(
                    cx.listener(|this, _, _, cx| this.send("close_lan", json!({}), cx)),
                )));
        } else if session.open {
            body = body
                .child(heading(format!(
                    "Hosting on {}",
                    session.address.as_deref().unwrap_or("LAN")
                )))
                .child(text(if session.locked {
                    "New joins are paused. Connected players can keep playing.".into()
                } else if session.invite.as_deref().is_some_and(|v| v.starts_with("blockloom-relay/")) {
                    "This room is private. Share the invite with guests and keep the host pass to yourself.".into()
                } else if self.announce {
                    "Anyone on this LAN can join.".into()
                } else {
                    "Only share your invite with players you trust.".into()
                }))
                .child(
                    row()
                        .child(frame::button(kit, "Copy private invite", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Some(invite) = this.session.invite.as_ref() {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        invite.clone(),
                                    ));
                                    this.note =
                                        "Invite copied. It expires when you stop hosting.".into();
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(
                            frame::button(
                                kit,
                                if session.locked {
                                    "Allow joins"
                                } else {
                                    "Pause joins"
                                },
                                false,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send("lock_lan", json!({"locked":!this.session.locked}), cx)
                            })),
                        )
                        .child(frame::button(kit, "Stop hosting", false).on_click(
                            cx.listener(|this, _, _, cx| this.send("close_lan", json!({}), cx)),
                        )),
                )
                .child(heading(format!(
                    "Guests  {} / {}",
                    session.guests.len(),
                    session.max_guests
                )));
            for &id in &session.guests {
                body = body.child(
                    row().justify_between().child(format!("Guest {id}")).child(
                        frame::action_button(kit, format!("kick-{id}"), "Disconnect", false, true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send("kick_guest", json!({"id":id}), cx)
                            })),
                    ),
                );
            }
        } else {
            body = body
                .child(heading("Host address and port".into()))
                .child(self.address.clone())
                .child(text(if self.announce {
                    "Anyone on this LAN can discover and join the game.".into()
                } else {
                    "Guests will need a private invite. Use port 0 to choose a free port.".into()
                }))
                .child(
                    row().child(
                        frame::button(kit, "Host game", true)
                            .on_click(cx.listener(|this, _, _, cx| this.host(cx))),
                    ),
                )
                .child(heading("Join a game or host through a relay".into()))
                .child(text(
                    "Use the same game as the host. Joining replaces this run.".into(),
                ))
                .child(
                    row().child(
                        frame::button(kit, "Paste invite or host pass", false)
                            .on_click(cx.listener(|this, _, _, cx| this.paste(cx))),
                    ),
                );
            if let Some((address, code)) = &self.pasted {
                let action = if code.starts_with("blockloom-host/") {
                    "Host via relay"
                } else {
                    "Join game"
                };
                body = body.child(row().child(format!("{address}")).child(
                    frame::button(kit, action, true).on_click(cx.listener(|this, _, _, cx| {
                        if let Some((_, invite)) = this.pasted.take() {
                            if invite.starts_with("blockloom-host/") {
                                this.send(
                                    "open_relay",
                                    json!({"pass": invite, "max_guests":this.session.max_guests}),
                                    cx,
                                );
                            } else {
                                this.send("join_lan", json!({"invite":invite}), cx);
                            }
                        }
                    })),
                ));
            }
        }
        if let Some(error) = &session.error {
            body = body.child(text(error.clone()).text_color(kit.c("danger")));
        }
        if !self.note.is_empty() {
            body = body.child(text(self.note.clone()));
        }
        div()
            .id("multiplayer")
            .size_full()
            .list_scroll_y(window, cx)
            .child(body)
    }
}

impl Editor {
    pub(super) fn open_multiplayer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let inset = 2. * frame::inset(window);
        let width = (f64::from(window.viewport_size().width) - inset - 32.).clamp(300., 450.);
        let height = (f64::from(window.viewport_size().height) - inset - 132.).clamp(180., 344.);
        let body = cx.new(|cx| Panel::new(self, width - 52., window, cx));
        let spec = Dialog {
            title: "Multiplayer".into(),
            width,
            content_height: height,
            show_close: true,
            buttons: vec![("Done".into(), true)],
        };
        let view =
            cx.new(|cx| StitchDialog::new(self.kit.clone(), spec, body.clone().into(), window, cx));
        self.show_dialog(view, Content::Multiplayer(body), window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{endpoint, preview, snapshot};
    use serde_json::json;

    #[test]
    fn preparing_guests_is_one_undo_step_and_preserves_the_primary_player() {
        const CHILD: &str = "BLOCKLOOM_GUEST_SETUP_TEST";
        let Some(root) = std::env::var_os(CHILD) else {
            let folder = tempfile::tempdir().unwrap();
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap()])
                .env(CHILD, folder.path())
                .env("HOME", folder.path())
                .env("BLOCKLOOM_DATA_DIR", folder.path())
                .status()
                .unwrap();
            assert!(result.success());
            return;
        };
        let backend = blockloom_app::Backend::start(blockloom_app::AppHandle::new(|_| {}));
        let run = |cmd: &str, args| {
            backend
                .dispatch(cmd, args)
                .unwrap_or_else(|e| panic!("{cmd}: {e}"))
        };
        run(
            "create_project",
            json!({"location":std::path::Path::new(&root),"name":"Guest setup","mode":"TwoD","sample":"top-down"}),
        );
        run(
            "set_multiplayer",
            json!({"settings":{"enabled":true,"max_guests":2}}),
        );
        let setup = || {
            let message = serde_json::from_str(&backend.frontend_state().unwrap()).unwrap();
            let crate::updates::Message::Full(state) = message else {
                panic!("Missing full state")
            };
            assert!(state["project"]["scenes"][0].get("actors").is_none());
            super::setup(&state).unwrap().unwrap()
        };
        let start = setup();
        assert_eq!(start[0].motors, ["Player"]);
        assert!(start[1].motors.is_empty() && start[1].missing > 0);
        run("add_guest_player", json!({"player":2}));
        let after = setup();
        assert_eq!(after[1].motors, ["Player 2"]);
        assert_eq!(after[1].missing, 0);
        assert_eq!(after[2], start[2]);
        assert!(
            backend
                .dispatch("add_guest_player", json!({"player":2}))
                .is_err()
        );
        run("undo", json!({}));
        assert_eq!(setup(), start);
        run("redo", json!({}));
        assert_eq!(setup(), after);
        run("add_guest_actions", json!({}));
        assert_eq!(setup()[2].missing, 0);
        run("undo", json!({}));
        assert_eq!(setup(), after);
    }

    #[test]
    fn only_the_host_can_select_an_automatic_port() {
        assert!(endpoint("127.0.0.1:0", true).is_some());
        for bad in [
            "127.0.0.1:0",
            "192.168.1.10",
            "255.255.255.255:9",
            "[::]:400",
            "224.0.0.1:7",
        ] {
            assert!(endpoint(bad, false).is_none());
        }
    }
    #[test]
    fn preview_exposes_just_the_numeric_endpoint_and_never_dials_on_paste() {
        let hex = "ab".repeat(32);
        let code = format!("blockloom-lan/1|[::1]:7000|{hex}|{hex}|{hex}");
        let (addr, stored) = preview(&format!(" {code}\n")).unwrap();
        assert_eq!(addr.to_string(), "[::1]:7000");
        assert_eq!(stored, code);
        assert!(preview(&format!("{code}|extra")).is_none());
        assert!(preview(&code.replace("ab", "!!")).is_none());
        assert!(preview("not an invite").is_none());
        let pass = format!("blockloom-host/1|127.0.0.1:7676|{hex}|{hex}");
        assert_eq!(preview(&pass).unwrap().0.port(), 7676);
        let room = format!("blockloom-relay/1|[::1]:7000|{hex}|{hex}|{hex}|{hex}|{hex}");
        assert_eq!(preview(&room).unwrap().0.port(), 7000);
        assert!(preview(&room.replace("relay", "lan")).is_none());
    }
    #[test]
    fn a_stopped_run_never_keeps_an_old_invite_in_the_panel() {
        let mut live = json!({"running":true, "lan_session":{"enabled":true,"max_guests":4,
            "open":true,"address":"127.0.0.1:7777","invite":"private","guests":[7],"error":null}});
        assert!(snapshot(&live).open);
        live["running"] = false.into();
        assert!(snapshot(&live).invite.is_none());
    }
}
