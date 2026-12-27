//! Private game rooms for hosts and guests that can only make outbound connections.
//! Each hop is pinned QUIC. The game still performs its own end-to-end handshake.
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::game::{hex, unhex, unicast};
use crate::{Event, Fingerprint, Identity, PeerId, Server, ServerOptions};
use boring::memcmp;
use ring::rand::{SecureRandom, SystemRandom};

mod command;
mod tunnel;
pub use command::run;
pub(crate) use tunnel::Tunnel;

pub(crate) const ALPN: &[u8] = b"blockloom-room/1";
const HOST: u8 = 1;
const GUEST: u8 = 2;
const READY: u8 = 3;
const PING: u8 = 4;
const HEADER: usize = 13;
const PART: usize = 1100;
const WAIT: Duration = Duration::from_secs(8);
const IDLE: Duration = Duration::from_secs(15);
// A phone can suspend an empty room briefly to share its invite.
const HOST_IDLE: Duration = Duration::from_secs(75);
pub const MAX_ROOMS: usize = 32;

pub(crate) fn random() -> Result<[u8; 32], String> {
    let mut bytes = [0; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "No system randomness: check the operating system")?;
    Ok(bytes)
}

/// A private authorization for one concurrent host. Never put this in a game.
#[derive(Clone, PartialEq, Eq)]
pub struct HostPass {
    pub address: SocketAddr,
    pub fingerprint: Fingerprint,
    secret: [u8; 32],
}

impl HostPass {
    pub fn encode(&self) -> String {
        format!(
            "blockloom-host/1|{}|{}|{}",
            self.address,
            self.fingerprint,
            hex(&self.secret)
        )
    }

    pub fn decode(text: &str) -> Result<Self, String> {
        const BAD: &str = "Invalid host pass: copy the complete pass from the relay operator";
        if text.len() > 256 {
            return Err(BAD.into());
        }
        let fields: Vec<_> = text.split('|').collect();
        let ["blockloom-host/1", address, fingerprint, secret] = fields.as_slice() else {
            return Err(BAD.into());
        };
        let address = address.parse::<SocketAddr>().map_err(|_| BAD)?;
        if !unicast(address) || address.port() == 0 || fingerprint.len() != 64 {
            return Err(BAD.into());
        }
        Ok(Self {
            address,
            fingerprint: fingerprint.parse().map_err(|_| BAD)?,
            secret: unhex(secret).map_err(|_| BAD)?,
        })
    }
}

/// Guest credentials are generated anew each time a room opens.
#[derive(Clone, PartialEq, Eq)]
pub struct Room {
    pub fingerprint: Fingerprint,
    pub(crate) token: [u8; 32],
}

enum Role {
    Waiting {
        expires: Instant,
        hello: Vec<u8>,
    },
    Host {
        slot: usize,
        token: [u8; 32],
        limit: usize,
    },
    Guest {
        host: PeerId,
        reply: Instant,
    },
}

/// Only authenticated host/guest pairs can exchange packets. No arbitrary destinations.
pub struct Relay {
    server: Server,
    pin: Fingerprint,
    slots: Vec<[u8; 32]>,
    peers: BTreeMap<PeerId, Role>,
}

impl Relay {
    pub fn bind(address: SocketAddr, rooms: usize) -> Result<Self, String> {
        if !(1..=MAX_ROOMS).contains(&rooms) {
            return Err(format!("Invalid room limit: choose 1 to {MAX_ROOMS}"));
        }
        let identity = Identity::generate(&["blockloom-relay"]).map_err(|e| e.to_string())?;
        let server = Server::bind_for(
            address,
            &identity,
            ServerOptions {
                max_peers: rooms * 17 + 8,
                idle_timeout: HOST_IDLE,
                ..Default::default()
            },
            ALPN,
        )
        .map_err(|e| e.to_string())?;
        Ok(Self {
            server,
            pin: identity.fingerprint(),
            slots: (0..rooms).map(|_| random()).collect::<Result<_, _>>()?,
            peers: BTreeMap::new(),
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.server.local_addr()
    }

    pub fn pass(&self, slot: usize, address: SocketAddr) -> Result<HostPass, String> {
        if !unicast(address) || address.port() == 0 {
            return Err("Missing relay address: advertise a reachable IP and UDP port".into());
        }
        Ok(HostPass {
            address,
            fingerprint: self.pin,
            secret: *self
                .slots
                .get(slot)
                .ok_or("Unknown room: select an existing slot")?,
        })
    }

    pub fn occupancy(&self) -> (usize, usize) {
        self.peers.values().fold((0, 0), |(h, g), role| match role {
            Role::Host { .. } => (h + 1, g),
            Role::Guest { .. } => (h, g + 1),
            Role::Waiting { .. } => (h, g),
        })
    }

    fn admit(&self, hello: &[u8], now: Instant) -> Option<Role> {
        match hello {
            [HOST, limit @ 1..=16, rest @ ..] if rest.len() == 64 => {
                let (secret, room) = rest.split_at(32);
                let slot = self.slots.iter().position(|s| memcmp::eq(s, secret))?;
                if self.peers.values().any(|p| matches!(p, Role::Host { slot: s, token, .. } if *s == slot || memcmp::eq(token, room))) {
                    return None;
                }
                Some(Role::Host {
                    slot,
                    token: room.try_into().ok()?,
                    limit: usize::from(*limit),
                })
            }
            [GUEST, token @ ..] if token.len() == 32 => {
                let (host, limit) = self.peers.iter().find_map(|(&id, p)| match p {
                    Role::Host {
                        token: secret,
                        limit,
                        ..
                    } if memcmp::eq(secret, token) => Some((id, *limit)),
                    _ => None,
                })?;
                let guests = self
                    .peers
                    .values()
                    .filter(|p| matches!(p, Role::Guest { host: h, .. } if *h == host))
                    .count();
                (guests < limit).then_some(Role::Guest { host, reply: now })
            }
            _ => None,
        }
    }

    fn remove(&mut self, id: PeerId) {
        if let Some(Role::Host { .. }) = self.peers.remove(&id) {
            self.peers.retain(|peer, p| {
                let leave = matches!(p, Role::Guest { host, .. } if *host == id);
                if leave {
                    self.server.kick(*peer, "Room closed");
                }
                !leave
            });
        }
    }

    fn route(&mut self, id: PeerId, mut data: Vec<u8>, now: Instant) -> bool {
        if data == [PING] && matches!(self.peers.get(&id), Some(Role::Host { .. })) {
            let _ = self.server.send_datagram(id, &[PING]);
            return true;
        }
        if !(HEADER + 1..=HEADER + PART).contains(&data.len()) {
            return false;
        }
        let dest = PeerId(u64::from_be_bytes(data[..8].try_into().unwrap()));
        let target = match self.peers.get(&id) {
            Some(Role::Host { .. }) => {
                // Replies can still be in flight when the guest leaves.
                let Some(Role::Guest { host, reply }) = self.peers.get_mut(&dest) else {
                    return true;
                };
                if *host != id {
                    return true;
                }
                *reply = now;
                data[..8].fill(0);
                dest
            }
            Some(Role::Guest { host, .. }) if dest.0 == 0 => {
                data[..8].copy_from_slice(&id.0.to_be_bytes());
                *host
            }
            _ => return false,
        };
        let _ = self.server.send_datagram(target, &data);
        true
    }

    fn event(&mut self, id: PeerId, event: Event, now: Instant) -> bool {
        match event {
            Event::Established => {
                self.peers.insert(
                    id,
                    Role::Waiting {
                        expires: now + WAIT,
                        hello: Vec::new(),
                    },
                );
            }
            Event::Closed { .. } => self.remove(id),
            Event::Stream {
                stream: 0,
                data,
                fin,
            } => {
                let Some(Role::Waiting { hello, .. }) = self.peers.get_mut(&id) else {
                    return false;
                };
                if hello.len() + data.len() > 66 {
                    return false;
                }
                hello.extend(data);
                if fin {
                    let hello = std::mem::take(hello);
                    let Some(role) = self.admit(&hello, now) else {
                        return false;
                    };
                    self.peers.insert(id, role);
                    return self.server.send_stream(id, 0, &[READY], true).is_ok();
                }
            }
            Event::Stream { .. } => return false,
            Event::Datagram(data) => return self.route(id, data, now),
        }
        true
    }

    pub fn poll(&mut self) {
        let now = Instant::now();
        for (id, event) in self.server.poll() {
            if !self.event(id, event, now) {
                self.remove(id);
                self.server.kick(id, "Room unavailable");
            }
        }
        self.peers.retain(|id, p| {
            let expired = match p {
                Role::Waiting { expires, .. } => now >= *expires,
                Role::Guest { reply, .. } => now.duration_since(*reply) >= IDLE,
                Role::Host { .. } => false,
            };
            if expired {
                self.server.kick(*id, "Room timed out");
            }
            !expired
        });
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.server.next_deadline()
    }
}
