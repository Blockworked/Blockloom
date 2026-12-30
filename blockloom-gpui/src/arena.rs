//! Play a private preview of the saved arena. Closing stdin ends the host and both clients.
use super::{Context, Editor, Kit, frame};
use blockloom_core::multiplayer::cohort::{Profile, Rules};
use gpui::{Div, FontWeight, div, prelude::*, px, rgb};
#[cfg(any(test, all(target_os = "linux", target_arch = "x86_64")))]
use serde_json::Value;

pub(super) struct Preview {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pid: u32,
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    _control: std::process::ChildStdin,
}

impl Editor {
    pub(super) fn arena_preview(&self, width: f32, cx: &Context<Self>) -> Option<Div> {
        let value = &self.state["project"]["multiplayer"]["cohort"];
        if value.is_null() {
            return None;
        }
        let Rules { profile, arena } = serde_json::from_value(value.clone()).ok()?;
        let profile = match profile {
            Profile::Confirmed => "Confirmed arena",
            Profile::Rollback => "Rollback arena",
        };
        let target = match (arena.cooperative, arena.target) {
            (true, 1) => "Collect one star together".to_owned(),
            (true, n) => format!("Take turns collecting {n} stars"),
            (false, 1) => "First to one star wins".to_owned(),
            (false, n) => format!("First to {n} stars wins"),
        };
        let rows: Vec<_> = arena.rows.iter().map(String::as_str).collect();
        let kit = &self.kit;
        let content = div()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .gap_2()
            .p_3()
            .text_size(px(13.))
            .text_color(kit.c("text"))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(16.))
                    .child(profile),
            )
            .child(target)
            .child(board(kit, &rows, (width - 32.).clamp(60., 470.), 300.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_x_4()
                    .text_color(kit.c("textDim"))
                    .child("1   WASD and Space")
                    .child("2   Arrows and Enter"),
            )
            .child(
                frame::button(kit, "Edit arena", false).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.project_settings_section("multiplayer", window, cx);
                    },
                )),
            );
        Some(
            div().size_full().child(
                div()
                    .id("arena-preview")
                    .overflow_y_scroll()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(content.my_auto()),
            ),
        )
    }

    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    pub(super) fn play_arena(&mut self, _: &mut Context<Self>) -> Result<(), String> {
        Err("Unsupported arena player: use the Linux x64 build".into())
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(super) fn play_arena(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        use std::{
            io::{BufRead, BufReader},
            process::Stdio,
        };
        if self.arena.is_some() {
            return Ok(());
        }
        let project = saved(&self.state)?;
        let mut child =
            blockloom_core::process::background_command(blockloom_protocol::runtime_path())
                .arg("--cohort-preview")
                .arg(project)
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| {
                    format!(
                        "Cannot open the arena ({e}): install blockloom-runtime beside the editor"
                    )
                })?;
        let pid = child.id();
        self.arena = Some(Preview {
            pid,
            _control: child.stdin.take().unwrap(),
        });
        let (send, done) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let mut error = "Arena stopped unexpectedly: check the player installation".to_owned();
            let log = BufReader::new(child.stderr.take().unwrap());
            for line in log.lines().map_while(Result::ok) {
                if let Some(message) = line.strip_prefix("blockloom: ") {
                    error = message.to_owned();
                }
            }
            let failed = !child.wait().is_ok_and(|status| status.success());
            let _ = send.try_send(failed.then_some(error));
        });
        cx.spawn(async move |this, cx| {
            if let Ok(error) = done.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if this.arena.as_ref().is_some_and(|p| p.pid == pid) {
                        this.arena = None;
                        if error.is_some() {
                            this.error = error;
                        }
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        Ok(())
    }
}

/// The star markers show all possible landing cells, including while editing an incomplete map.
pub(super) fn board(kit: &Kit, rows: &[&str], width: f32, height: f32) -> Div {
    let cols = rows.iter().map(|s| s.len()).max().unwrap_or(0).clamp(5, 21);
    let size = (width / cols as f32)
        .min(height / rows.len().clamp(5, 13) as f32)
        .floor();
    let mut grid = div()
        .flex_none()
        .flex()
        .flex_col()
        .bg(rgb(0x22293a))
        .rounded(px(4.))
        .overflow_hidden();
    for row in rows.iter().take(13) {
        let mut line = div().flex().flex_none().h(px(size));
        for tile in row.bytes().take(21) {
            let mut cell = div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(size))
                .border_1()
                .border_color(rgb(0x262e42))
                .bg(rgb(0x2b354e));
            let icon = |name, tone| frame::icon(kit, name, (size * 0.78).floor(), tone);
            cell = match tile {
                b'#' => cell.bg(rgb(0x526380)),
                b'1' | b'2' => cell
                    .text_size(px(size * 0.8))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(0x162235))
                    .rounded(px(size * 0.26))
                    .bg(rgb(if tile == b'1' { 0x6ed1ff } else { 0xff9a7e }))
                    .child(char::from(tile).to_string()),
                b'*' => cell.child(icon("star", "#ffd16b")),
                b'+' => cell.bg(rgb(0x14664f)).child(icon("plus", "#90ffcc")),
                b'|' => cell.child(icon("pause", "#ffb449")),
                b'=' | b'~' => cell
                    .bg(rgb(0x463456))
                    .child(icon("move-horizontal", "#cf9fff")),
                b'.' => cell,
                _ => cell.child(icon("x", "#ff8181")),
            };
            line = line.child(cell);
        }
        grid = grid.child(line);
    }
    grid
}

#[cfg(any(test, all(target_os = "linux", target_arch = "x86_64")))]
fn saved(state: &Value) -> Result<&str, String> {
    if state["coedit"]["role"] == "guest" {
        return Err("Only the project owner can preview an arena: open a local copy".into());
    }
    if state["sync"]["stale"] == true {
        return Err("Arena changed on disk: reload the project before Play".into());
    }
    state["project_path"]
        .as_str()
        .filter(|_| state["sync"]["dirty"] == false)
        .ok_or_else(|| "Arena has unsaved changes: save the project before Play".to_owned())
}

#[test]
fn preview_requires_a_saved_current_local_copy() {
    use serde_json::json;
    let mut state = json!({"project_path":"arena","sync":{"dirty":false}});
    assert_eq!(saved(&state).unwrap(), "arena");
    state["coedit"]["role"] = json!("guest");
    assert!(saved(&state).is_err());
    state["coedit"] = Value::Null;
    for key in ["dirty", "stale"] {
        state["sync"][key] = json!(true);
        assert!(saved(&state).is_err());
        state["sync"][key] = json!(false);
    }
    state["project_path"] = Value::Null;
    assert!(saved(&state).is_err());
}
