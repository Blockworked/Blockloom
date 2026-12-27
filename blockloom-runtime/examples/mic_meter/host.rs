//! The player owns consent, stream lifetime and the alternative control.

use super::meter::{Meter, Port, Reading};
use std::{sync::Arc, time::Duration};

#[derive(Default, Clone, Copy)]
pub enum Gesture {
    #[default]
    None,
    Request,
    Allow,
    Adjust(u8),
    Stop,
    Leave,
}

struct Session {
    port: Arc<Port>,
    deadline: Duration,
    serial: u32,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.port.close();
    }
}

#[derive(Default)]
pub struct Host {
    prompt: Option<Duration>,
    session: Option<Session>,
    pub unavailable: bool,
    pub reading: Option<Reading>,
    pub toggle: bool,
    pub turns: u8,
}

impl Host {
    pub fn asking(&self) -> bool {
        self.prompt.is_some()
    }

    pub fn active(&self) -> bool {
        self.session.is_some()
    }

    fn stop(&mut self, unavailable: bool) {
        self.prompt = None;
        self.session = None;
        self.reading = None;
        self.unavailable = unavailable;
    }

    pub fn update(
        &mut self,
        now: Duration,
        gesture: Gesture,
        start: impl FnOnce(Arc<Port>) -> bool,
    ) {
        self.prompt = self.prompt.filter(|until| now < *until);
        match gesture {
            Gesture::Leave => {
                self.toggle = false;
                self.stop(false);
            }
            Gesture::Stop => self.stop(false),
            Gesture::Request if !self.active() => {
                self.unavailable = false;
                self.prompt = Some(now + Duration::from_secs(10));
            }
            Gesture::Allow if self.prompt.take().is_some() => {
                let session = Session {
                    port: Arc::default(),
                    deadline: now + Duration::from_secs(5),
                    serial: 0,
                };
                session.port.keep_alive();
                if start(session.port.clone()) {
                    self.session = Some(session);
                } else {
                    self.stop(true);
                }
            }
            Gesture::Adjust(change) => {
                if let Some(session) = &self.session {
                    session.port.adjust(change);
                    self.reading = None;
                }
            }
            _ => {}
        }

        let Some(session) = &mut self.session else {
            return;
        };
        session.port.keep_alive();
        if session.port.closed() || now >= session.deadline {
            self.stop(true);
        } else if let Some((serial, reading)) = session.port.read()
            && serial != session.serial
        {
            self.reading = Some(reading);
            session.serial = serial;
            session.deadline = now + Duration::from_millis(300);
        }
    }

    pub fn blow(&self, button: bool) -> bool {
        button
            || self.toggle
            || (self.reading.is_some_and(|reading| reading.held)
                && self
                    .session
                    .as_ref()
                    .is_some_and(|session| !session.port.closed()))
    }

    pub fn tick(&mut self, button: bool) {
        if self.turns < 100 && self.blow(button) {
            self.turns += 1;
            if self.turns == 100 {
                self.stop(false);
                self.toggle = false;
            }
        }
    }
}

/// One 20 ms window of the study's synthetic signal per fixed step.
pub struct Fixture {
    port: Arc<Port>,
    meter: Meter,
}

impl Fixture {
    pub fn new(port: Arc<Port>) -> Self {
        Self {
            port,
            meter: Meter::new(48_000, 1).unwrap(),
        }
    }

    pub fn tick(&mut self, loud: bool) {
        if self.port.closed() {
            return;
        }
        let mut samples = [0.0_f32; 960];
        if loud {
            for (i, sample) in samples.iter_mut().enumerate() {
                *sample = (i as f32 * std::f32::consts::TAU / 48.0).sin() * 0.5;
            }
        }
        self.meter.feed(&samples, &self.port, |v| v);
    }
}
