//! A launcher-owned socket pair carries just the other player's five buttons.
use super::*;
use std::{
    io,
    os::unix::net::UnixDatagram,
    time::{Duration, Instant},
};

const EXPIRY: Duration = Duration::from_millis(150);

fn fit(width: u32, height: u32, scale: f64) -> (u32, u32) {
    let space = width.saturating_sub(44) / 2;
    let max = height.saturating_sub(110) as f64 * 900. / 650.;
    let w = space.min(max as u32).min((scale * 900.) as u32).max(1);
    (w, (w * 650 / 900).max(1))
}

// Apply once after assignment. Keep the user's later resizes and window positions.
pub(super) fn arrange(
    mut placed: Local<bool>,
    game: Res<MatchView>,
    monitors: Query<(&bevy::window::Monitor, Has<bevy::window::PrimaryMonitor>)>,
    mut window: Single<&mut Window, With<PrimaryWindow>>,
) {
    if *placed {
        return;
    }
    let Some(seat) = game.seat else { return };
    let Some((monitor, _)) = monitors.iter().max_by_key(|(_, primary)| *primary) else {
        return;
    };
    let (w, h) = fit(
        monitor.physical_width,
        monitor.physical_height,
        monitor.scale_factor,
    );
    let x = (monitor.physical_width as i32 / 2 - w as i32 - 10) + seat as i32 * (w as i32 + 20);
    let at = monitor.physical_position + IVec2::new(x, 60);
    window.resolution.set_physical_resolution(w, h);
    window.position = bevy::window::WindowPosition::At(at);
    *placed = true;
}

#[test]
fn shared_windows_fit_a_laptop_and_scaled_desktop() {
    for (width, height, scale) in [(1280, 720, 1.), (1920, 1080, 1.), (3840, 2160, 2.)] {
        let (w, h) = fit(width, height, scale);
        assert!(w * 2 + 44 <= width && h + 110 <= height);
        assert!(w >= 600 && h >= 430);
    }
}

const BINDINGS: [[KeyCode; 5]; 2] = {
    use KeyCode::*;
    [
        [KeyW, KeyA, KeyS, KeyD, Space],
        [ArrowUp, ArrowLeft, ArrowDown, ArrowRight, Enter],
    ]
};

fn mask(keys: &ButtonInput<KeyCode>, seat: usize) -> u8 {
    let mut bits = 0;
    for (i, key) in BINDINGS[seat].into_iter().enumerate() {
        if keys.pressed(key) || keys.just_pressed(key) {
            bits |= 1 << i;
        }
    }
    bits
}

#[derive(Resource)]
pub(super) struct SharedKeys {
    socket: UnixDatagram,
    buttons: ButtonInput<KeyCode>,
    focused: bool,
    forwarding: bool,
    drained: Option<Instant>,
    received: Option<Instant>,
}

impl SharedKeys {
    pub(super) fn new(socket: UnixDatagram) -> io::Result<Self> {
        if !socket.peer_addr()?.is_unnamed() {
            return Err(io::Error::other("expected a private socket pair"));
        }
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            buttons: default(),
            focused: false,
            forwarding: false,
            drained: Some(Instant::now()),
            received: None,
        })
    }

    // Fold both control sets into the same local input. Only rising edges fire a dash.
    fn apply(&mut self, bits: u8) {
        for (i, key) in BINDINGS[0].into_iter().enumerate() {
            if bits & (1 << i) == 0 {
                self.buttons.release(key);
            } else {
                self.buttons.press(key);
            }
        }
    }

    pub(super) fn sample(
        &mut self,
        keyboard: &ButtonInput<KeyCode>,
        focused: bool,
        game: &MatchView,
        now: Instant,
    ) -> (&ButtonInput<KeyCode>, bool) {
        let playing = game.seat.is_some() && game.confirmed.intermission == 0;
        let changed = std::mem::replace(&mut self.focused, focused) != focused;
        let previous = self.drained.replace(now);
        let stale = !focused
            && self
                .received
                .or(previous)
                .is_none_or(|last| now.duration_since(last) > EXPIRY);
        let reset = changed || stale || !playing || game.rearm;
        if reset {
            self.buttons.reset_all();
            self.received = None;
            self.forwarding = false;
        }
        self.buttons.clear();
        let mut frame = [0; 17];
        frame[..8].copy_from_slice(&game.lease.term.to_le_bytes());
        frame[8..16].copy_from_slice(&game.lease.generation.to_le_bytes());
        if playing && focused {
            let seat = game.seat.unwrap();
            self.apply(mask(keyboard, seat));
            let other = mask(keyboard, 1 - seat);
            self.forwarding |= other == 0;
            if self.forwarding {
                frame[16] = other;
            }
            let _ = self.socket.send(&frame);
        } else if changed && !focused {
            let _ = self.socket.send(&frame);
        }

        // A queued sample can be as old as the previous drain. Drop the backlog after a stall.
        let mut packet = [0; 18];
        for _ in 0..256 {
            let Ok(len) = self.socket.recv(&mut packet) else {
                return (
                    &self.buttons,
                    !changed && playing && (focused || self.received.is_some()),
                );
            };
            if !focused && !reset && len == 17 && packet[..16] == frame[..16] && packet[16] < 32 {
                self.apply(packet[16]);
                self.received = previous;
            }
        }
        self.buttons.reset_all();
        self.received = None;
        self.drained = None;
        (&self.buttons, false)
    }
}

#[test]
fn masks_expire_and_queued_samples_cannot_cross_a_stall_or_lease() {
    use blockloom_core::multiplayer::cohort::{Profile, Rules};
    let mut game = MatchView::new(&Rules {
        arena: Arena::default(),
        profile: Profile::Rollback,
    })
    .unwrap();
    game.seat = Some(1);
    game.lease.term = 7;
    game.lease.generation = 2;
    game.rearm = false;
    let (a, b) = UnixDatagram::pair().unwrap();
    let mut peer = SharedKeys::new(b).unwrap();
    let idle = ButtonInput::default();
    let start = Instant::now();
    let mut frame = [0; 17];
    frame[0] = 7;
    frame[8] = 2;
    frame[16] = 17;
    a.send(&frame).unwrap();
    let (keys, active) = peer.sample(&idle, false, &game, start);
    assert!(active && keys.just_pressed(KeyCode::Space));
    let (keys, active) = peer.sample(&idle, false, &game, start + EXPIRY / 2);
    assert!(active && keys.pressed(KeyCode::KeyW) && !keys.just_pressed(KeyCode::Space));
    a.send(&frame).unwrap();
    let later = start + EXPIRY * 2;
    let (keys, active) = peer.sample(&idle, false, &game, later);
    assert!(!active && !keys.pressed(KeyCode::KeyW));
    game.lease.generation += 1;
    a.send(&frame).unwrap();
    assert!(!peer.sample(&idle, false, &game, later).1);
    frame[8] = 3;
    a.send(&frame).unwrap();
    assert!(peer.sample(&idle, false, &game, later).1);
    game.confirmed.intermission = 1;
    a.send(&frame).unwrap();
    assert!(!peer.sample(&idle, false, &game, later).1);
    game.confirmed.intermission = 0;
    assert!(!peer.sample(&idle, false, &game, later).1);
}
