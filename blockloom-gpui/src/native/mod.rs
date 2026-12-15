//! The host window determines which display can consume the runtime's ring.
mod wayland;
mod x11;

use crate::ring::Route;
use anyhow::Result;
use gpui::{Bounds, Pixels, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub enum Native {
    Wayland(Box<wayland::Native>),
    X11(Box<x11::Plane>),
}

impl Native {
    pub fn new(window: &Window, route: &Route) -> Result<Option<Self>> {
        match HasWindowHandle::window_handle(window)?.as_raw() {
            RawWindowHandle::Wayland(_) => Ok(Some(Self::Wayland(Box::new(wayland::Native::new(
                window, route,
            )?)))),
            RawWindowHandle::Xcb(handle) if std::env::var_os("BLOCKLOOM_GPUI_MJPEG").is_none() => {
                Ok(Some(Self::X11(Box::new(x11::Plane::new(
                    handle.window.get(),
                    route,
                )?))))
            }
            _ => Ok(None),
        }
    }

    pub fn direct(&self) -> bool {
        match self {
            Self::Wayland(host) => host.direct(),
            Self::X11(_) => true,
        }
    }

    pub fn pointer(&mut self) -> Option<&mut wayland::Native> {
        match self {
            Self::Wayland(host) => Some(host),
            Self::X11(_) => None,
        }
    }

    pub fn present(&mut self, bounds: Bounds<Pixels>, scale: f32) -> Result<bool> {
        match self {
            Self::Wayland(host) => host.present(bounds),
            Self::X11(host) => host.present(bounds, scale),
        }
    }
}
