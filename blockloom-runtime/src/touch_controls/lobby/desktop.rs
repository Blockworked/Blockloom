//! Keep the selection owner alive on X11 until the player exits.
#[cfg(target_os = "macos")]
use arboard::SetExtApple;
#[cfg(unix)]
#[cfg(not(target_os = "macos"))]
use arboard::SetExtLinux;
#[cfg(windows)]
use arboard::SetExtWindows;
use std::cell::RefCell;

thread_local! {
    static BOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
}

pub(super) fn invite(copy: Option<&str>) -> Result<String, ()> {
    BOARD.with_borrow_mut(|board| {
        if board.is_none() {
            *board = Some(arboard::Clipboard::new().map_err(|_| ())?);
        }
        let board = board.as_mut().ok_or(())?;
        if let Some(invite) = copy {
            let options = board.set().exclude_from_history();
            #[cfg(windows)]
            let options = options.exclude_from_cloud().exclude_from_monitoring();
            options.text(invite.to_owned()).map_err(|_| ())?;
            Ok(String::new())
        } else {
            board.get_text().map_err(|_| ())
        }
    })
}
