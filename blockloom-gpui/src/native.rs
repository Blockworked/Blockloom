//! Present shared Vulkan images in a transparent-to-input Wayland subsurface.
use crate::ring::{Images, Link, Route};
use anyhow::{Result, ensure};
use gpui::{Bounds, Pixels, Window};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use std::{
    os::{fd::AsFd, unix::net::UnixStream},
    sync::mpsc,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer, wl_compositor, wl_pointer, wl_registry, wl_seat, wl_subcompositor,
        wl_subsurface, wl_surface,
    },
};
use wayland_protocols::wp::{
    linux_dmabuf::zv1::client::{zwp_linux_buffer_params_v1 as params, zwp_linux_dmabuf_v1 as dma},
    pointer_constraints::zv1::client::{
        zwp_locked_pointer_v1 as lock, zwp_pointer_constraints_v1 as constraints,
    },
    relative_pointer::zv1::client::{
        zwp_relative_pointer_manager_v1 as manager, zwp_relative_pointer_v1 as relative,
    },
    viewporter::client::{wp_viewport, wp_viewporter},
};

const FORMAT: u32 = u32::from_le_bytes(*b"XB24");

#[derive(Default)]
struct Events {
    has_pointer: bool,
    modifiers: Vec<u64>,
    buffers: Vec<Option<wl_buffer::WlBuffer>>,
    failed: bool,
    released: Vec<usize>,
    active: Option<lock::ZwpLockedPointerV1>,
    locked: bool,
    lost: bool,
    delta: (f64, f64),
}
delegate_noop!(Events: ignore wl_compositor::WlCompositor);
delegate_noop!(Events: ignore wl_surface::WlSurface);
delegate_noop!(Events: ignore wayland_client::protocol::wl_region::WlRegion);
delegate_noop!(Events: ignore wl_subcompositor::WlSubcompositor);
delegate_noop!(Events: ignore wl_subsurface::WlSubsurface);
delegate_noop!(Events: ignore wp_viewporter::WpViewporter);
delegate_noop!(Events: ignore wp_viewport::WpViewport);
impl Dispatch<wl_seat::WlSeat, ()> for Events {
    fn event(
        s: &mut Self,
        _: &wl_seat::WlSeat,
        e: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: wayland_client::WEnum::Value(caps),
        } = e
        {
            s.has_pointer = caps.contains(wl_seat::Capability::Pointer);
        }
    }
}
delegate_noop!(Events: ignore constraints::ZwpPointerConstraintsV1);
delegate_noop!(Events: ignore manager::ZwpRelativePointerManagerV1);
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Events {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<dma::ZwpLinuxDmabufV1, ()> for Events {
    fn event(
        s: &mut Self,
        _: &dma::ZwpLinuxDmabufV1,
        e: dma::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let dma::Event::Modifier {
            format: FORMAT,
            modifier_hi,
            modifier_lo,
        } = e
        {
            let modifier = (u64::from(modifier_hi) << 32) | u64::from(modifier_lo);
            if modifier != 0x00ff_ffff_ffff_ffff {
                s.modifiers.push(modifier);
            }
        }
    }
}
impl Dispatch<params::ZwpLinuxBufferParamsV1, usize> for Events {
    fn event(
        s: &mut Self,
        p: &params::ZwpLinuxBufferParamsV1,
        e: params::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match e {
            params::Event::Created { buffer } => s.buffers[*index] = Some(buffer),
            params::Event::Failed => s.failed = true,
            _ => {}
        }
        p.destroy();
    }
    wayland_client::event_created_child!(Events,params::ZwpLinuxBufferParamsV1,[
        params::EVT_CREATED_OPCODE => (wl_buffer::WlBuffer,())
    ]);
}
impl Dispatch<wl_buffer::WlBuffer, ()> for Events {
    fn event(
        s: &mut Self,
        b: &wl_buffer::WlBuffer,
        _: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let Some(i) = s.buffers.iter().position(|v| v.as_ref() == Some(b)) {
            s.released.push(i);
        }
    }
}
delegate_noop!(Events: ignore wl_pointer::WlPointer);
impl Dispatch<lock::ZwpLockedPointerV1, ()> for Events {
    fn event(
        s: &mut Self,
        proxy: &lock::ZwpLockedPointerV1,
        e: lock::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if s.active.as_ref() != Some(proxy) {
            return;
        }
        match e {
            lock::Event::Locked => s.locked = true,
            lock::Event::Unlocked => {
                s.locked = false;
                s.lost = true;
            }
            _ => {}
        }
    }
}
impl Dispatch<relative::ZwpRelativePointerV1, ()> for Events {
    fn event(
        s: &mut Self,
        _: &relative::ZwpRelativePointerV1,
        e: relative::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if s.locked
            && let relative::Event::RelativeMotion {
                dx_unaccel,
                dy_unaccel,
                ..
            } = e
        {
            s.delta.0 += dx_unaccel;
            s.delta.1 += dy_unaccel;
        }
    }
}

struct Plane {
    child: wl_surface::WlSurface,
    sub: wl_subsurface::WlSubsurface,
    viewport: wp_viewport::WpViewport,
    dma: dma::ZwpLinuxDmabufV1,
    sockets: mpsc::Receiver<UnixStream>,
    link: Option<Link>,
    since: Instant,
    shown: bool,
    geometry: [i32; 4],
}
impl Drop for Plane {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.sub.destroy();
        self.child.destroy();
        self.dma.destroy();
    }
}

pub struct Native {
    queue: EventQueue<Events>,
    events: Events,
    parent: wl_surface::WlSurface,
    plane: Option<Plane>,
    pointer: Option<wl_pointer::WlPointer>,
    constraints: Option<constraints::ZwpPointerConstraintsV1>,
    manager: Option<manager::ZwpRelativePointerManagerV1>,
    grab: Option<(lock::ZwpLockedPointerV1, relative::ZwpRelativePointerV1)>,
    conn: Connection,
}

impl Native {
    pub fn new(window: &Window, route: &Route) -> Result<Self> {
        let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) = (
            window.display_handle()?.as_raw(),
            HasWindowHandle::window_handle(window)?.as_raw(),
        ) else {
            anyhow::bail!("not Wayland")
        };
        // SAFETY: GPUI's platform owns the display for the application lifetime.
        // Only the window's Game entity uses this guest queue on the UI thread.
        let conn = Connection::from_backend(unsafe {
            wayland_backend::client::Backend::from_foreign_display(display.display.as_ptr().cast())
        });
        // SAFETY: the matching Wayland window handle is a live wl_surface on that display.
        let id = unsafe {
            wayland_backend::client::ObjectId::from_ptr(
                wl_surface::WlSurface::interface(),
                surface.surface.as_ptr().cast(),
            )
        }?;
        let parent = wl_surface::WlSurface::from_id(&conn, id)?;
        let (globals, mut queue) = registry_queue_init::<Events>(&conn)?;
        let q = queue.handle();
        let seat = globals.bind::<wl_seat::WlSeat, _, _>(&q, 5..=7, ()).ok();
        let constraints = globals.bind(&q, 1..=1, ()).ok();
        let manager = globals.bind(&q, 1..=1, ()).ok();
        let dma = globals
            .bind::<dma::ZwpLinuxDmabufV1, _, _>(&q, 3..=3, ())
            .ok();
        let mut events = Events::default();
        queue.roundtrip(&mut events)?;
        let pointer = seat.and_then(|seat| {
            let pointer = events.has_pointer.then(|| seat.get_pointer(&q, ()));
            seat.release();
            pointer
        });

        let plane = if let Some(dma) = &dma
            && !events.modifiers.is_empty()
            && std::env::var_os("BLOCKLOOM_GPUI_MJPEG").is_none()
            && let Ok(vp) = globals.bind::<wp_viewporter::WpViewporter, _, _>(&q, 1..=1, ())
        {
            let compositor = globals.bind::<wl_compositor::WlCompositor, _, _>(&q, 4..=4, ())?;
            let subs = globals.bind::<wl_subcompositor::WlSubcompositor, _, _>(&q, 1..=1, ())?;

            let child = compositor.create_surface(&q, ());
            let region = compositor.create_region(&q, ());
            child.set_input_region(Some(&region));
            region.destroy();
            let sub = subs.get_subsurface(&child, &parent, &q, ());
            sub.set_desync();
            let viewport = vp.get_viewport(&child, &q, ());
            vp.destroy();
            subs.destroy();
            Some(Plane {
                child,
                sub,
                viewport,
                dma: dma.clone(),
                sockets: route.listen(),
                link: None,
                since: Instant::now(),
                shown: false,
                geometry: [0; 4],
            })
        } else {
            None
        };
        if plane.is_none()
            && let Some(dma) = dma
        {
            dma.destroy();
        }
        globals.destroy();
        Ok(Self {
            queue,
            events,
            parent,
            plane,
            pointer,
            constraints,
            manager,
            grab: None,
            conn,
        })
    }
    pub fn direct(&self) -> bool {
        self.plane.is_some()
    }
    pub fn locked(&self) -> bool {
        self.events.locked
    }
    pub fn capturing(&self) -> bool {
        self.grab.is_some()
    }
    pub fn unlock(&mut self) {
        self.events.active = None;
        self.events.lost = false;
        if let Some((lock, relative)) = self.grab.take() {
            lock.destroy();
            relative.destroy();
        }
        self.events.locked = false;
        self.events.delta = (0., 0.);
    }
    pub fn lock(&mut self) -> bool {
        if self.grab.is_some() {
            return true;
        }
        let (Some(pointer), Some(constraints), Some(manager)) =
            (&self.pointer, &self.constraints, &self.manager)
        else {
            return false;
        };
        let q = self.queue.handle();
        let relative = manager.get_relative_pointer(pointer, &q, ());
        let lock = constraints.lock_pointer(
            &self.parent,
            pointer,
            None,
            constraints::Lifetime::Oneshot,
            &q,
            (),
        );
        self.events.active = Some(lock.clone());
        self.grab = Some((lock, relative));
        true
    }
    pub fn motion(&mut self) -> (bool, (f64, f64)) {
        let _ = self.queue.dispatch_pending(&mut self.events);
        if self.events.delta != (0., 0.) && std::env::var_os("BLOCKLOOM_GPUI_TRACE").is_some() {
            eprintln!(
                "Game view: locked {} delta {:?}",
                self.locked(),
                self.events.delta
            );
        }
        (
            std::mem::take(&mut self.events.lost),
            std::mem::take(&mut self.events.delta),
        )
    }
    fn import(&mut self, images: Images) -> Result<()> {
        let p = self.plane.as_ref().unwrap();
        ensure!(
            self.events.modifiers.contains(&images.modifier),
            "unsupported dma-buf modifier"
        );
        self.events.buffers.resize(images.planes.len(), None);
        for (i, (fd, offset, stride)) in images.planes.into_iter().enumerate() {
            let params = p.dma.create_params(&self.queue.handle(), i);
            params.add(
                fd.as_fd(),
                0,
                offset,
                stride,
                (images.modifier >> 32) as u32,
                images.modifier as u32,
            );
            params.create(
                images.width as i32,
                images.height as i32,
                FORMAT,
                params::Flags::empty(),
            );
        }
        // Asynchronous create lets a rejected import fall back without a protocol error.
        self.queue.roundtrip(&mut self.events)?;
        ensure!(
            !self.events.failed && self.events.buffers.iter().all(Option::is_some),
            "dma-buf import refused"
        );
        eprintln!(
            "Game view: imported {} dma-bufs, modifier {:#x}",
            self.events.buffers.len(),
            images.modifier
        );
        Ok(())
    }
    pub fn present(&mut self, b: Bounds<Pixels>) -> Result<bool> {
        let Some(p) = &mut self.plane else {
            return Ok(false);
        };
        if let Ok(socket) = p.sockets.try_recv() {
            ensure!(p.link.is_none(), "runtime replaced its frame socket");
            p.link = Some(Link::start(
                socket,
                self.events
                    .modifiers
                    .iter()
                    .copied()
                    .filter(|&m| m != 0)
                    .collect(),
            )?);
            p.since = Instant::now();
        }
        ensure!(
            p.shown || p.since.elapsed() < Duration::from_secs(12),
            "no shared frame received"
        );
        let Some(link) = &p.link else {
            return Ok(false);
        };
        match link.images.try_recv() {
            Ok(images) => self.import(images)?,
            Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("frame socket closed"),
            _ => {}
        }
        let p = self.plane.as_mut().unwrap();
        let link = p.link.as_ref().unwrap();
        for i in self.events.released.drain(..) {
            link.release(i);
        }
        link.tick();
        let [x, y, w, h] = [b.origin.x, b.origin.y, b.size.width, b.size.height]
            .map(|v| f32::from(v).round() as i32);
        if w <= 0 || h <= 0 {
            return Ok(p.shown);
        }
        let moved = p.geometry != [x, y, w, h];
        if moved {
            p.geometry = [x, y, w, h];
            p.sub.set_position(x, y);
            p.viewport.set_destination(w, h);
        }
        if !self.events.buffers.is_empty()
            && let Some(i) = link.present()
        {
            p.child.attach(self.events.buffers[i].as_ref(), 0, 0);
            p.child.damage_buffer(0, 0, i32::MAX, i32::MAX);
            p.child.commit();
            p.shown = true;
        } else if moved && p.shown {
            p.child.commit();
        }
        self.conn.flush()?;
        Ok(p.shown)
    }
    pub fn fallback(&mut self) {
        self.plane = None;
        for b in self.events.buffers.drain(..).flatten() {
            b.destroy();
        }
    }
}
impl Drop for Native {
    fn drop(&mut self) {
        self.unlock();
        self.fallback();
        if let Some(pointer) = self.pointer.take() {
            pointer.release();
        }
        if let Some(c) = self.constraints.take() {
            c.destroy();
        }
        if let Some(m) = self.manager.take() {
            m.destroy();
        }
        let _ = self.conn.flush();
    }
}
