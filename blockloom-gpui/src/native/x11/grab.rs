//! A view-sized confinement window keeps GPUI's XI2 buttons and scrolling.
use super::device_rect;
use anyhow::{Context, Result, ensure};
use gpui::{Bounds, Pixels};
use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use x11rb::{
    CURRENT_TIME, NONE, connection::Connection, protocol::xproto::*,
    rust_connection::RustConnection, xcb_ffi::XCBConnection,
};

pub struct Grab {
    conn: RustConnection,
    parent: Window,
    region: Window,
    rect: [i32; 4],
}

impl Grab {
    pub fn new(
        window: &gpui::Window,
        parent: Window,
        bounds: Bounds<Pixels>,
        held: bool,
    ) -> Result<Self> {
        let RawDisplayHandle::Xcb(display) = window.display_handle()?.as_raw() else {
            anyhow::bail!("missing XCB display");
        };
        let ptr = display.connection.context("missing XCB connection")?;
        // SAFETY: the window outlives this non-owning wrapper. Only GPUI reads events.
        let owner = unsafe { XCBConnection::from_raw_xcb_connection(ptr.as_ptr(), false) }?;
        let rect = device_rect(bounds, window.scale_factor()).context("empty Game view")?;
        Self::acquire(&owner, parent, rect, held)
    }

    fn acquire(
        owner: &impl Connection,
        parent: Window,
        rect: [i32; 4],
        held: bool,
    ) -> Result<Self> {
        let [x, y, w, h] = rect;
        let (conn, _) = x11rb::connect(None)?;
        let region = conn.generate_id()?;
        conn.create_window(
            0,
            region,
            parent,
            x.try_into()?,
            y.try_into()?,
            w.try_into()?,
            h.try_into()?,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )?
        .check()?;
        let cursor = invisible_cursor(&conn, parent)?;
        conn.map_window(region)?.check()?;
        ensure!(
            conn.get_input_focus()?.reply()?.focus == parent,
            "Game window lost focus"
        );

        // Replace GPUI's implicit XI2 button grab on a drag or recapture click.
        if held {
            owner.ungrab_pointer(CURRENT_TIME)?;
        }
        let status = owner
            .grab_pointer(
                true,
                parent,
                EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
                region,
                cursor,
                CURRENT_TIME,
            )?
            .reply()?
            .status;
        ensure!(
            status == GrabStatus::SUCCESS,
            "X11 grab refused ({status:?})"
        );
        if std::env::var_os("BLOCKLOOM_GPUI_TRACE").is_some() {
            eprintln!("Game view: X11 pointer captured");
        }
        let grab = Self {
            conn,
            parent,
            region,
            rect,
        };
        grab.center()?;
        Ok(grab)
    }

    fn center(&self) -> Result<()> {
        let [_, _, w, h] = self.rect;
        self.conn
            .warp_pointer(
                NONE,
                self.region,
                0,
                0,
                0,
                0,
                (w / 2) as i16,
                (h / 2) as i16,
            )?
            .check()?;
        Ok(())
    }

    pub fn motion(&mut self, bounds: Bounds<Pixels>, scale: f32) -> Result<(f64, f64)> {
        let rect = device_rect(bounds, scale).context("empty Game view")?;
        let [x, y, w, h] = rect;
        ensure!(
            self.conn.get_input_focus()?.reply()?.focus == self.parent,
            "Game window lost focus"
        );
        let pointer = self.conn.query_pointer(self.parent)?.reply()?;
        ensure!(pointer.child == self.region, "X11 confinement lost");
        if rect != self.rect {
            let attrs = ConfigureWindowAux::new()
                .x(x)
                .y(y)
                .width(w as u32)
                .height(h as u32);
            self.conn.configure_window(self.region, &attrs)?.check()?;
            self.rect = rect;
            self.center()?;
            return Ok((0., 0.));
        }
        let dx = i32::from(pointer.win_x) - (x + w / 2);
        let dy = i32::from(pointer.win_y) - (y + h / 2);
        if dx != 0 || dy != 0 {
            // Undo only the sampled displacement. Later motion survives the round trip.
            self.conn.warp_pointer(
                self.parent,
                NONE,
                x.try_into()?,
                y.try_into()?,
                w.try_into()?,
                h.try_into()?,
                (-dx).try_into()?,
                (-dy).try_into()?,
            )?;
            self.conn.flush()?;
        }
        let delta = (dx as f64 / scale as f64, dy as f64 / scale as f64);
        if delta != (0., 0.) && std::env::var_os("BLOCKLOOM_GPUI_TRACE").is_some() {
            eprintln!("Game view: locked true delta {delta:?}");
        }
        Ok(delta)
    }
}

impl Drop for Grab {
    fn drop(&mut self) {
        if std::env::var_os("BLOCKLOOM_GPUI_TRACE").is_some() {
            eprintln!("Game view: X11 pointer released");
        }
        // X releases the grab when its confinement window disappears, even on disconnect.
        if let Ok(cookie) = self.conn.destroy_window(self.region) {
            let _ = cookie.check();
        }
    }
}

fn invisible_cursor(conn: &RustConnection, drawable: Drawable) -> Result<Cursor> {
    let mask = conn.generate_id()?;
    let gc = conn.generate_id()?;
    let cursor = conn.generate_id()?;
    conn.create_pixmap(1, mask, drawable, 1, 1)?.check()?;
    conn.create_gc(gc, mask, &CreateGCAux::new().foreground(0))?
        .check()?;
    conn.poly_fill_rectangle(
        mask,
        gc,
        &[Rectangle {
            x: 0,
            y: 0,
            width: 1,
            height: 1,
        }],
    )?
    .check()?;
    conn.create_cursor(cursor, mask, mask, 0, 0, 0, 0, 0, 0, 0, 0)?
        .check()?;
    Ok(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    #[ignore = "needs a disposable X server without a window manager"]
    fn private_x11_grab_recenters_resizes_and_releases() -> Result<()> {
        let display = std::env::var("BLOCKLOOM_GPUI_TEST_X11_DISPLAY")?;
        ensure!(
            !display.is_empty() && display == std::env::var("DISPLAY")?,
            "use a private X display"
        );
        let (owner, screen) = XCBConnection::connect(None)?;
        let root = owner.setup().roots[screen].root;
        let parent = owner.generate_id()?;
        owner
            .create_window(
                0,
                parent,
                root,
                0,
                0,
                640,
                480,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new(),
            )?
            .check()?;
        owner.map_window(parent)?.check()?;
        owner
            .set_input_focus(InputFocus::PARENT, parent, CURRENT_TIME)?
            .check()?;
        let bounds = Bounds::new(point(px(30.), px(20.)), size(px(200.), px(150.)));
        let rect = device_rect(bounds, 2.).unwrap();
        let mut grab = Grab::acquire(&owner, parent, rect, false)?;
        assert_eq!(grab.motion(bounds, 2.)?, (0., 0.));
        owner
            .warp_pointer(NONE, parent, 0, 0, 0, 0, 299, 148)?
            .check()?;
        assert_eq!(grab.motion(bounds, 2.)?, (19.5, -21.));
        assert_eq!(grab.motion(bounds, 2.)?, (0., 0.));
        assert_eq!(grab.motion(bounds, 1.)?, (0., 0.));
        assert_eq!(grab.motion(bounds, 1.)?, (0., 0.));
        owner
            .warp_pointer(NONE, parent, 0, 0, 0, 0, 500, 400)?
            .check()?;
        let at = owner.query_pointer(parent)?.reply()?;
        assert_eq!((at.win_x, at.win_y), (229, 169));
        owner
            .set_input_focus(InputFocus::PARENT, root, CURRENT_TIME)?
            .check()?;
        assert!(grab.motion(bounds, 1.).is_err());
        drop(grab);
        assert!(Grab::acquire(&owner, parent, rect, false).is_err());
        owner
            .warp_pointer(NONE, parent, 0, 0, 0, 0, 500, 400)?
            .check()?;
        let at = owner.query_pointer(parent)?.reply()?;
        assert_eq!((at.win_x, at.win_y), (500, 400));
        Ok(())
    }
}
