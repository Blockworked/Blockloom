//! The host window determines which display can consume the runtime's ring.
mod wayland;
mod x11;

use crate::ring::Route;
use anyhow::Result;
use gpui::{Bounds, Pixels, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub enum Native {
    Wayland(Box<wayland::Native>),
    X11 {
        parent: u32,
        grab: Option<Box<x11::Grab>>,
        plane: Option<Box<x11::Plane>>,
    },
}

impl Native {
    pub fn new(window: &Window, route: &Route) -> Result<Option<Self>> {
        match HasWindowHandle::window_handle(window)?.as_raw() {
            RawWindowHandle::Wayland(_) => Ok(Some(Self::Wayland(Box::new(wayland::Native::new(
                window, route,
            )?)))),
            RawWindowHandle::Xcb(handle) => {
                let parent = handle.window.get();
                let plane = if std::env::var_os("BLOCKLOOM_GPUI_MJPEG").is_none() {
                    match x11::Plane::new(parent, route) {
                        Ok(plane) => Some(Box::new(plane)),
                        Err(e) => {
                            eprintln!("Game view: {e:#}, using MJPEG");
                            None
                        }
                    }
                } else {
                    None
                };
                Ok(Some(Self::X11 {
                    parent,
                    grab: None,
                    plane,
                }))
            }
            _ => Ok(None),
        }
    }

    pub fn direct(&self) -> bool {
        match self {
            Self::Wayland(host) => host.direct(),
            Self::X11 { plane, .. } => plane.is_some(),
        }
    }

    pub fn capturing(&self) -> bool {
        match self {
            Self::Wayland(host) => host.capturing(),
            Self::X11 { grab, .. } => grab.is_some(),
        }
    }

    pub fn locked(&self) -> bool {
        match self {
            Self::Wayland(host) => host.locked(),
            Self::X11 { grab, .. } => grab.is_some(),
        }
    }

    pub fn unlock(&mut self) {
        match self {
            Self::Wayland(host) => host.unlock(),
            Self::X11 { grab, .. } => *grab = None,
        }
    }

    pub fn lock(&mut self, window: &Window, bounds: Bounds<Pixels>, held: bool) -> Result<bool> {
        match self {
            Self::Wayland(host) => Ok(host.lock()),
            Self::X11 { parent, grab, .. } => {
                if grab.is_none() {
                    *grab = Some(Box::new(x11::Grab::new(window, *parent, bounds, held)?));
                }
                Ok(true)
            }
        }
    }

    pub fn motion(&mut self, bounds: Bounds<Pixels>, scale: f32) -> (bool, (f64, f64)) {
        match self {
            Self::Wayland(host) => host.motion(),
            Self::X11 {
                grab: Some(grab), ..
            } => match grab.motion(bounds, scale) {
                Ok(delta) => (false, delta),
                Err(e) => {
                    eprintln!("Game view: {e:#}, releasing pointer");
                    (true, (0., 0.))
                }
            },
            Self::X11 { grab: None, .. } => (false, (0., 0.)),
        }
    }

    pub fn fallback(&mut self) {
        self.unlock();
        match self {
            Self::Wayland(host) => host.fallback(),
            Self::X11 { plane, .. } => *plane = None,
        }
    }

    pub fn size(&self) -> Option<(u32, u32)> {
        match self {
            Self::Wayland(host) => host.size(),
            Self::X11 { plane, .. } => plane.as_ref()?.size(),
        }
    }

    pub fn present(
        &mut self,
        bounds: Bounds<Pixels>,
        scale: f32,
        viewport: crate::ring::Viewport,
    ) -> Result<bool> {
        match self {
            Self::Wayland(host) => host.present(bounds, viewport),
            Self::X11 {
                plane: Some(plane), ..
            } => plane.present(bounds, scale, viewport),
            Self::X11 { plane: None, .. } => Ok(false),
        }
    }
}
