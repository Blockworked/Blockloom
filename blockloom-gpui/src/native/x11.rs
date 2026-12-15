//! EGL samples the runtime's dma-bufs directly into a scaled X11 child.
mod grab;
pub use grab::Grab;
mod renderer;

use crate::ring::{Route, Session};
use anyhow::{Context, Result, ensure};
use gpui::{Bounds, Pixels};
use renderer::{Egl, Renderer};
use x11rb::{
    connection::Connection,
    protocol::{Event, shape, xproto::*},
    rust_connection::RustConnection,
};

pub struct Plane {
    session: Session,
    // Drop EGL before closing the X connection that owns the window and colormap.
    renderer: Renderer,
    egl: Egl,
    conn: RustConnection,
    child: Window,
    geometry: Option<[i32; 4]>,
    current: Option<usize>,
    repaint: bool,
}

impl Plane {
    pub fn new(parent: Window, route: &Route) -> Result<Self> {
        let (conn, screen) = x11rb::connect(None)?;
        let version = shape::query_version(&conn)?.reply()?;
        ensure!(
            (version.major_version, version.minor_version) >= (1, 1),
            "X Shape 1.1 unavailable"
        );

        let mut egl = Egl::new()?;
        let visual = egl.visual()?;
        let depth = conn.setup().roots[screen]
            .allowed_depths
            .iter()
            .find(|d| d.visuals.iter().any(|v| v.visual_id == visual))
            .context("EGL visual unavailable on the X screen")?
            .depth;
        let map = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, map, parent, visual)?
            .check()?;
        let child = conn.generate_id()?;
        let attrs = CreateWindowAux::new()
            .border_pixel(0)
            .colormap(map)
            .event_mask(EventMask::EXPOSURE);
        conn.create_window(
            depth,
            child,
            parent,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &attrs,
        )?
        .check()?;
        // An empty input shape leaves GPUI's XI2 events, focus and drag tracking intact.
        shape::rectangles(
            &conn,
            shape::SO::SET,
            shape::SK::INPUT,
            ClipOrdering::UNSORTED,
            child,
            0,
            0,
            &[],
        )?
        .check()?;
        let renderer = egl.attach(child)?;
        Ok(Self {
            session: Session::new(route),
            egl,
            renderer,
            conn,
            child,
            geometry: None,
            current: None,
            repaint: false,
        })
    }

    pub fn size(&self) -> Option<(u32, u32)> {
        self.session.size
    }

    pub fn present(
        &mut self,
        bounds: Bounds<Pixels>,
        scale: f32,
        viewport: crate::ring::Viewport,
    ) -> Result<bool> {
        self.session.viewport = viewport;
        let images = self.session.poll(
            &self.egl.modifiers,
            self.current.is_some(),
            f32::from(bounds.size.width) <= 0.,
        )?;
        let Some(link) = &self.session.link else {
            return Ok(false);
        };
        if images.is_none() && !self.renderer.ready() {
            return Ok(false);
        }
        let mut redraw = std::mem::take(&mut self.repaint);
        while let Some(event) = self.conn.poll_for_event()? {
            if matches!(event, Event::Expose(_)) {
                redraw = true;
            }
        }

        let geometry = device_rect(bounds, scale);
        if geometry != self.geometry {
            if let Some([x, y, w, h]) = geometry {
                let attrs = ConfigureWindowAux::new()
                    .x(x)
                    .y(y)
                    .width(w as u32)
                    .height(h as u32);
                self.conn.configure_window(self.child, &attrs)?.check()?;
                // Some drivers replace the back buffer only on the next swap.
                self.repaint = true;
                redraw = true;
            } else {
                self.conn.unmap_window(self.child)?.check()?;
            }
        }

        let _current = self.egl.current()?;
        if let Some(images) = images {
            self.current = None;
            self.renderer.import(&self.egl, images)?;
        }
        self.renderer.release_completed(self.current, link)?;
        if let Some([_, _, w, h]) = geometry {
            let map = self.geometry.is_none() || self.current.is_none();
            if let Some(next) = link.present() {
                self.current = Some(next);
                redraw = true;
            }
            if redraw && let Some(index) = self.current {
                if map {
                    self.conn.map_window(self.child)?.check()?;
                }
                self.renderer.draw(&self.egl, index, w, h)?;
                if map && std::env::var_os("BLOCKLOOM_GPUI_TRACE").is_some() {
                    eprintln!(
                        "Game view: X11 presented {w}x{h} on child {:#x}",
                        self.child
                    );
                }
            }
        }
        self.geometry = geometry;
        Ok(self.current.is_some())
    }
}

// GPUI reports logical coordinates. Round opposite edges to keep adjacent pixels aligned.
fn device_rect(bounds: Bounds<Pixels>, scale: f32) -> Option<[i32; 4]> {
    let to_device = |p: Pixels| (f32::from(p) * scale).round() as i32;
    let x = to_device(bounds.origin.x);
    let y = to_device(bounds.origin.y);
    let w = to_device(bounds.origin.x + bounds.size.width) - x;
    let h = to_device(bounds.origin.y + bounds.size.height) - y;
    (w > 0 && h > 0).then_some([x, y, w, h])
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    #[test]
    fn scale_edges_and_hide_an_empty_view() {
        let bounds = Bounds::new(point(px(10.), px(31.)), size(px(641.), px(480.75)));
        assert_eq!(device_rect(bounds, 1.25), Some([13, 39, 801, 601]));
        assert_eq!(device_rect(bounds, 2.), Some([20, 62, 1282, 962]));
        assert_eq!(device_rect(Bounds::default(), 1.), None);
    }
}
