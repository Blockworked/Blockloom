//! Command-line launch requests shared with the Hub's installed editors.
use serde_json::{Value, json};
use std::{ffi::OsString, path::PathBuf};

pub(super) fn activate_from_hub(window: &gpui::Window) {
    #[cfg(target_os = "linux")]
    if switch_from_x11_hub(window).unwrap_or(false) {
        return;
    }
    window.activate_window();
}

// GPUI's regular activation request can leave the editor behind its launcher
// on X11. Only request a task switch while the Hub is still in front. Keep
// normal activation policy if the user has moved on to another application.
#[cfg(target_os = "linux")]
fn switch_from_x11_hub(window: &gpui::Window) -> anyhow::Result<bool> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{
        connection::Connection,
        protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask},
    };
    let RawWindowHandle::Xcb(handle) = HasWindowHandle::window_handle(window)?.as_raw() else {
        return Ok(false);
    };
    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let active = conn
        .intern_atom(false, b"_NET_ACTIVE_WINDOW")?
        .reply()?
        .atom;
    let foreground = conn
        .get_property(false, root, active, AtomEnum::WINDOW, 0, 1)?
        .reply()?;
    let Some(hub) = foreground.value32().and_then(|mut ids| ids.next()) else {
        return Ok(false);
    };
    let class = conn
        .get_property(false, hub, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 64)?
        .reply()?;
    if class.value != b"blockloom-hub\0blockloom-hub\0" {
        return Ok(false);
    }
    let switch = ClientMessageEvent::new(
        32,
        handle.window.get(),
        active,
        [2, x11rb::CURRENT_TIME, hub, 0, 0],
    );
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        switch,
    )?
    .check()?;
    Ok(true)
}

#[derive(Debug, PartialEq)]
pub(super) enum Startup {
    Library,
    Open(PathBuf),
    NewForm,
    Create(Value),
}

pub(super) fn parse(args: impl IntoIterator<Item = OsString>) -> Startup {
    let mut args = args.into_iter();
    match args.next() {
        Some(flag) if flag == "--project" => args
            .next()
            .map(|path| Startup::Open(path.into()))
            .unwrap_or(Startup::Library),
        Some(flag) if flag == "--new-project" => {
            let Some(name) = args.next() else {
                return Startup::NewForm;
            };
            let mut request = json!({"name": name.to_string_lossy(), "mode": "TwoD"});
            while let Some(key) = args.next() {
                match key.to_str() {
                    Some("--mode") => {
                        if args
                            .next()
                            .is_some_and(|mode| mode == "3d" || mode == "ThreeD")
                        {
                            request["mode"] = "ThreeD".into();
                        }
                    }
                    Some("--location" | "--sample") => {
                        if let Some(value) = args.next() {
                            let field = if key == "--location" {
                                "location"
                            } else {
                                "sample"
                            };
                            request[field] = value.to_string_lossy().into_owned().into();
                        }
                    }
                    _ => {}
                }
            }
            Startup::Create(request)
        }
        Some(path) if !path.to_string_lossy().starts_with("--") => Startup::Open(path.into()),
        _ => Startup::Library,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(args: &[&str]) -> Startup {
        parse(args.iter().map(OsString::from))
    }

    #[test]
    fn open_accepts_the_hub_flag_and_positional_folder() {
        assert_eq!(launch(&[]), Startup::Library);
        assert_eq!(launch(&["--project"]), Startup::Library);
        assert_eq!(
            launch(&["--project", "My Game"]),
            Startup::Open("My Game".into())
        );
        assert_eq!(launch(&["My Game"]), launch(&["--project", "My Game"]));
    }

    #[test]
    fn bare_new_opens_the_form_and_named_new_creates_the_requested_template() {
        assert_eq!(launch(&["--new-project"]), Startup::NewForm);
        assert_eq!(
            launch(&["--new-project", "New"]),
            Startup::Create(json!({"name":"New","mode":"TwoD"}))
        );
        for mode in ["3d", "ThreeD"] {
            assert_eq!(
                launch(&[
                    "--new-project",
                    "My Game",
                    "--mode",
                    mode,
                    "--location",
                    "/some dir",
                    "--sample",
                    "physics-playground"
                ]),
                Startup::Create(
                    json!({"name":"My Game","mode":"ThreeD","location":"/some dir","sample":"physics-playground"})
                )
            );
        }
    }
}
