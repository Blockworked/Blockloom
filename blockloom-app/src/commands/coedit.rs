//! Share for editing and Join: the open project edited by several editors
//! at once over the LAN (see `blockloom_collab`). Each person's undo takes
//! back only their own edits.

use super::{AppState, SharedState, auto_save, emit, lock, sync_runtime};
use crate::AppHandle;
use crate::state::LogLine;
use blockloom_collab::lan::{CoEdit, CoEditEvent, CoEditStatus, lan_address};
use std::net::SocketAddr;

/// Shares the open project. `bind` is a numeric `IP:port`; empty picks this
/// machine's LAN address and a free port.
pub(crate) fn share_edit(
    state: &SharedState,
    app: &AppHandle,
    bind: String,
) -> Result<CoEditStatus, String> {
    let mut s = lock(state)?;
    super::checkpoint::require_world(&s)?;
    let bind = if bind.trim().is_empty() {
        let ip =
            lan_address().ok_or("No LAN address found: connect to a network or give IP:port")?;
        SocketAddr::new(ip, 0)
    } else {
        bind.trim().parse().map_err(|_| "Use a numeric IP:port")?
    };
    if bind.ip().is_unspecified() || bind.ip().is_multicast() {
        return Err("Select a specific LAN interface".into());
    }
    start(&mut s, app, |project| CoEdit::share(bind, project))
}

/// Joins a shared project from its invite. The open project becomes the
/// shared one; its terrain stays, since terrain isn't shared.
pub(crate) fn join_edit(
    state: &SharedState,
    app: &AppHandle,
    invite: String,
) -> Result<CoEditStatus, String> {
    let mut s = lock(state)?;
    super::checkpoint::require_world(&s)?;
    start(&mut s, app, |project| CoEdit::join(&invite, project))
}

fn start(
    s: &mut AppState,
    app: &AppHandle,
    open_link: impl FnOnce(&blockloom_core::project::Project) -> Result<CoEdit, String>,
) -> Result<CoEditStatus, String> {
    super::commit(s);
    let open = s.open.as_mut().ok_or("Open a project first")?;
    if open.tracker.coedit.is_some() {
        return Err("Already editing with others: stop sharing first".into());
    }
    let coedit = open_link(&open.project)?;
    let status = coedit.status();
    // Old steps can't be undone safely under others' edits.
    open.tracker.history.clear();
    open.tracker.coedit = Some(coedit);
    s.layout.clear();
    emit(app, s);
    Ok(status)
}

/// Stops sharing or leaves. The project stays as it is now.
pub(crate) fn stop_edit(state: &SharedState, app: &AppHandle) -> Result<(), String> {
    let mut s = lock(state)?;
    super::commit(&mut s);
    if let Some(open) = s.open.as_mut()
        && open.tracker.coedit.take().is_some()
    {
        open.tracker.history.clear();
    }
    emit(app, &mut s);
    Ok(())
}

pub(crate) fn coedit_status(state: &SharedState) -> Result<Option<CoEditStatus>, String> {
    let s = lock(state)?;
    Ok(s.open
        .as_ref()
        .and_then(|open| open.tracker.coedit.as_ref())
        .map(CoEdit::status))
}

/// Takes in teammates' edits and comings and goings. The idle tick calls it.
pub(crate) fn poll_edit(state: &SharedState, app: &AppHandle) {
    let Ok(mut s) = state.lock() else {
        return;
    };
    let Some(coedit) = s.open.as_mut().and_then(|o| o.tracker.coedit.as_mut()) else {
        return;
    };
    let events = coedit.poll();
    if events.is_empty() {
        return;
    }
    let mut changed = false;
    for event in events {
        match event {
            CoEditEvent::Apply(change) => {
                if let Some(open) = s.open.as_mut() {
                    open.tracker.remote(&mut open.project, &change);
                    changed |= !change.is_empty();
                }
            }
            CoEditEvent::Peer(joined) => s.push_log(LogLine::say(
                "Co-editing".into(),
                if joined {
                    "Someone joined"
                } else {
                    "Someone left"
                }
                .into(),
            )),
            CoEditEvent::Closed(why) => {
                if let Some(open) = s.open.as_mut() {
                    open.tracker.coedit = None;
                    open.tracker.history.clear();
                }
                s.push_log(LogLine::error(
                    "Co-editing".into(),
                    format!("Stopped editing together: {why}"),
                ));
            }
        }
    }
    if changed {
        s.invalid_field_buffers.clear();
        auto_save(&mut s);
        sync_runtime(&mut s);
    }
    emit(app, &mut s);
}
