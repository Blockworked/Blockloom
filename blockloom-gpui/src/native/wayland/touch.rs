//! GPUI's Linux backend does not dispatch raw touches. Use the same guest
//! queue and logical surface coordinates as the input-transparent Game plane.
use super::{Events, Native};
use blockloom_protocol::{PreviewInput, TouchPhase};
use gpui::{Bounds, Pixels, Point, point, px};
use std::collections::BTreeMap;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, protocol::wl_touch};

enum Change {
    Down(i32, Point<Pixels>),
    Move(i32, Point<Pixels>),
    Up(i32),
    Cancel,
}

#[derive(Default)]
pub(super) struct Touch {
    pub(super) available: bool,
    proxy: Option<wl_touch::WlTouch>,
    pending: Vec<Change>,
    held: BTreeMap<i32, Contact>,
}

#[derive(Clone, Copy)]
struct Contact {
    at: Point<Pixels>,
    frame: Bounds<Pixels>,
}

impl Contact {
    fn input(self, id: i32, phase: TouchPhase) -> PreviewInput {
        let local = self.at - self.frame.origin;
        PreviewInput::Touch {
            id: u64::from(id.cast_unsigned()),
            phase,
            x: local.x.into(),
            y: local.y.into(),
            w: self.frame.size.width.into(),
            h: self.frame.size.height.into(),
        }
    }
}

impl Touch {
    pub(super) fn release(&mut self) {
        if let Some(proxy) = self.proxy.take() {
            proxy.release();
            self.pending.push(Change::Cancel);
        }
    }

    fn cancel(&mut self, out: &mut Vec<PreviewInput>) {
        for (id, last) in std::mem::take(&mut self.held) {
            out.push(last.input(id, TouchPhase::Cancel));
        }
    }

    fn drain(&mut self, frame: Option<Bounds<Pixels>>) -> Vec<PreviewInput> {
        let mut out = Vec::new();
        let Some(frame) = frame else {
            self.pending.clear();
            self.cancel(&mut out);
            return out;
        };
        for change in std::mem::take(&mut self.pending) {
            match change {
                Change::Down(id, at) => {
                    if let Some(old) = self.held.remove(&id) {
                        out.push(old.input(id, TouchPhase::Cancel));
                    }
                    if frame.contains(&at) {
                        let contact = Contact { at, frame };
                        self.held.insert(id, contact);
                        out.push(contact.input(id, TouchPhase::Start));
                    }
                }
                Change::Move(id, at) => {
                    if let Some(contact) = self.held.get_mut(&id) {
                        *contact = Contact { at, frame };
                        out.push(contact.input(id, TouchPhase::Move));
                    }
                }
                Change::Up(id) => {
                    // Wayland sends no position on up. Preserve the last sample
                    // and its geometry even if a new frame has arrived since.
                    if let Some(contact) = self.held.remove(&id) {
                        out.push(contact.input(id, TouchPhase::End));
                    }
                }
                Change::Cancel => self.cancel(&mut out),
            }
        }
        out
    }
}

impl Dispatch<wl_touch::WlTouch, u32> for Events {
    fn event(
        state: &mut Self,
        proxy: &wl_touch::WlTouch,
        event: wl_touch::Event,
        parent: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.touch.proxy.as_ref() != Some(proxy) {
            return;
        }
        let position = |x: f64, y: f64| point(px(x as f32), px(y as f32));
        let change = match event {
            wl_touch::Event::Down {
                surface, id, x, y, ..
            } if surface.id().protocol_id() == *parent => Change::Down(id, position(x, y)),
            wl_touch::Event::Motion { id, x, y, .. } => Change::Move(id, position(x, y)),
            wl_touch::Event::Up { id, .. } => Change::Up(id),
            wl_touch::Event::Cancel => Change::Cancel,
            _ => return,
        };
        state.touch.pending.push(change);
    }
}

impl Native {
    pub(crate) fn listening_for_touch(&self) -> bool {
        self.events.touch.proxy.is_some()
    }

    pub(crate) fn touches(&mut self, frame: Option<Bounds<Pixels>>) -> Vec<PreviewInput> {
        let touch = &mut self.events.touch;
        let frame =
            frame.filter(|b| touch.available && b.size.width > px(0.) && b.size.height > px(0.));
        if frame.is_none() && touch.proxy.is_some() {
            touch.release();
            let _ = self.conn.flush();
        } else if frame.is_some()
            && touch.proxy.is_none()
            && let Some(seat) = &self.seat
        {
            touch.proxy =
                Some(seat.get_touch(&self.queue.handle(), self.parent.id().protocol_id()));
            let _ = self.conn.flush();
        }
        touch.drain(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::{Change::*, Events, PreviewInput, Touch, TouchPhase};
    use gpui::{Bounds, Pixels, Point, point, px, size};
    use serde_json::json;
    use std::os::unix::net::UnixStream;
    use wayland_client::{
        Connection, Dispatch, Proxy, delegate_noop,
        protocol::{wl_compositor, wl_registry, wl_seat, wl_touch},
    };
    delegate_noop!(Events: ignore wl_registry::WlRegistry);

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn fitted() -> Bounds<Pixels> {
        crate::game::viewport::Sizing::default().bounds(
            Bounds::new(at(20., 30.), size(px(800.), px(600.))),
            1.5,
            (1200, 600),
        )
    }

    #[test]
    fn only_the_current_touch_proxy_and_game_surface_can_start_contacts() {
        // Allocate real Wayland client objects on a private socket without a display.
        let (client, _server) = UnixStream::pair().unwrap();
        let conn = Connection::from_socket(client).unwrap();
        let queue = conn.new_event_queue::<Events>();
        let q = queue.handle();
        let globals = conn.display().get_registry(&q, ());
        let compositor = globals.bind::<wl_compositor::WlCompositor, _, _>(1, 4, &q, ());
        let seat = globals.bind::<wl_seat::WlSeat, _, _>(2, 5, &q, ());
        let parent = compositor.create_surface(&q, ());
        let other = compositor.create_surface(&q, ());
        let id = parent.id().protocol_id();
        let old = seat.get_touch(&q, id);
        let current = seat.get_touch(&q, id);
        let mut state = Events::default();
        state.touch.proxy = Some(current.clone());
        for (proxy, surface, finger) in [
            (&old, parent.clone(), 1),
            (&current, other, 2),
            (&current, parent, 3),
        ] {
            let down = wl_touch::Event::Down {
                serial: 1,
                time: 1,
                surface,
                id: finger,
                x: 60.,
                y: 150.,
            };
            <Events as Dispatch<wl_touch::WlTouch, u32>>::event(
                &mut state, proxy, down, &id, &conn, &q,
            );
        }
        assert!(matches!(
            state.touch.drain(Some(fitted())).as_slice(),
            [PreviewInput::Touch {
                id: 3,
                phase: TouchPhase::Start,
                ..
            }]
        ));
        // Losing the capability must release every in-flight contact.
        <Events as Dispatch<wl_seat::WlSeat, ()>>::event(
            &mut state,
            &seat,
            wl_seat::Event::Capabilities {
                capabilities: wayland_client::WEnum::Value(wl_seat::Capability::Pointer),
            },
            &(),
            &conn,
            &q,
        );
        assert!(state.touch.proxy.is_none());
        assert!(matches!(
            state.touch.drain(None).as_slice(),
            [PreviewInput::Touch {
                id: 3,
                phase: TouchPhase::Cancel,
                ..
            }]
        ));
    }

    #[test]
    fn independent_contacts_use_the_visible_frame_and_release_outside() {
        let mut touch = Touch::default();
        touch.pending.extend([
            Down(17, at(50., 80.)), // top letterbox
            Down(1, at(120.5, 180.)),
            Down(2, at(220., 230.)),
            Move(17, at(50., 150.)),
            Move(1, at(0., 600.)),
            Up(2),
            Up(17),
            Up(1),
        ]);
        let events = touch.drain(Some(fitted()));
        assert_eq!(
            json!(events),
            json!([
                {"kind":"touch","phase":"start","id":1,"x":100.5,"y":50.0,"w":800.0,"h":400.0},
                {"kind":"touch","phase":"start","id":2,"x":200.0,"y":100.0,"w":800.0,"h":400.0},
                {"kind":"touch","phase":"move","id":1,"x":-20.0,"y":470.0,"w":800.0,"h":400.0},
                {"kind":"touch","phase":"end","id":2,"x":200.0,"y":100.0,"w":800.0,"h":400.0},
                {"kind":"touch","phase":"end","id":1,"x":-20.0,"y":470.0,"w":800.0,"h":400.0}
            ])
        );
        assert!(touch.held.is_empty());
    }

    #[test]
    fn move_uses_new_frame_after_resize_and_up_keeps_last_sample() {
        let mut touch = Touch::default();
        touch.pending.push(Down(-1, at(50., 180.)));
        touch.drain(Some(fitted()));
        touch.pending.push(Move(-1, at(75., 200.)));
        let resized = Bounds::new(at(40., 150.), size(px(320.), px(240.)));
        let moved = touch.drain(Some(resized));
        touch.pending.push(Up(-1));
        let ended = touch.drain(Some(fitted()));
        for (events, phase) in [(moved, TouchPhase::Move), (ended, TouchPhase::End)] {
            assert_eq!(
                events,
                [PreviewInput::Touch {
                    id: u64::from(u32::MAX),
                    phase,
                    x: 35.,
                    y: 50.,
                    w: 320.,
                    h: 240.
                }]
            );
        }
    }

    #[test]
    fn compositor_cancel_or_blur_lifts_each_active_contact_once() {
        for blur in [false, true] {
            let mut touch = Touch::default();
            touch
                .pending
                .extend([Down(5, at(120., 150.)), Down(6, at(140., 155.))]);
            touch.drain(Some(fitted()));
            let cancelled = if blur {
                // This last tap was still queued when focus left the preview.
                touch.pending.push(Down(7, at(120., 150.)));
                touch.drain(None)
            } else {
                touch.pending.push(Cancel);
                touch.drain(Some(fitted()))
            };
            assert_eq!(cancelled.len(), 2);
            for (expected, input) in [5, 6].into_iter().zip(cancelled) {
                assert!(
                    matches!(input, PreviewInput::Touch { id, phase: TouchPhase::Cancel, .. } if id == expected)
                );
            }
            touch
                .pending
                .extend([Up(5), Move(6, at(150., 200.)), Up(7), Cancel]);
            assert!(touch.drain(Some(fitted())).is_empty());
            touch.pending.extend([Down(5, at(120., 150.)), Up(5)]);
            assert!(matches!(
                touch.drain(Some(fitted())).as_slice(),
                [
                    PreviewInput::Touch {
                        id: 5,
                        phase: TouchPhase::Start,
                        ..
                    },
                    PreviewInput::Touch {
                        id: 5,
                        phase: TouchPhase::End,
                        ..
                    }
                ]
            ));
        }
    }
}
