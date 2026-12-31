//! Shared guards for adopting a reviewed copy in the local library.
use crate::state::{AppState, OpenProject};
use blockloom_core::sync;
#[cfg(not(target_os = "linux"))]
use std::fs;
use std::{path::Path, sync::atomic::Ordering};

fn exclusive(s: &AppState, open: &OpenProject) -> Result<(), String> {
    let ours = sync::read_lock(&open.dir)
        .is_some_and(|l| l.session == s.session_id && l.pid == sync::own_pid());
    if !ours
        || !open.owns_lock
        || open.attached
        || open.tracker.coedit.is_some()
        || open.tracker.in_group()
    {
        return Err("Shared or busy project: finish the edit and reopen as the sole owner".into());
    }
    Ok(())
}

pub(super) fn check_access(s: &AppState, open: &OpenProject) -> Result<(), String> {
    exclusive(s, open)?;
    if open.loaded_revision() == 0 || sync::read_revision(&open.dir) != open.loaded_revision() {
        return Err("The project changed on disk: review the changes and reopen it".into());
    }
    Ok(())
}

pub(super) fn check_owner(s: &AppState, open: &OpenProject) -> Result<(), String> {
    check_access(s, open)?;
    clean(open)
}

/// Only for a new copy with its own content digest. The source is never written.
pub(super) fn check_copy_source(s: &AppState, open: &OpenProject) -> Result<(), String> {
    if open.loaded_revision() != 0 {
        return check_owner(s, open);
    }
    exclusive(s, open)?;
    clean(open)?;
    match sync::revision_path(&open.dir).symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        _ => Err("Missing or changed revision: save the source and reopen it".into()),
    }
}

fn clean(open: &OpenProject) -> Result<(), String> {
    if open.dirty.load(Ordering::SeqCst) || !open.tracker.unsaved.is_empty() {
        return Err("There are unsaved changes: save them before opening a review".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn publish_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: Both absolute paths are NUL-terminated and live for the syscall.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
pub(super) fn publish_new(from: &Path, to: &Path) -> std::io::Result<()> {
    // Unix rename can replace empty directories. Reserve this name first.
    #[cfg(unix)]
    fs::create_dir(to)?;
    fs::rename(from, to)
}
