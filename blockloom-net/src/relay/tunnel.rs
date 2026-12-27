use super::{ALPN, GUEST, HEADER, HOST, HostPass, PART, PING, READY, Room, WAIT};
use crate::{Client, ClientOptions, Event, MAX_UDP_PAYLOAD, NetError};
use std::collections::{BTreeMap, VecDeque};
use std::net::{Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

// The outer connection uses 1200 byte UDP packets, including on IPv6.
// A game packet is either whole, or has two independently lossy parts.
const WHOLE: u8 = 0;
const FIRST: u8 = 1;
const LAST: u8 = 2;
const PULSE: Duration = Duration::from_secs(2);
const LIMIT: usize = 256;
const PREFIX: u128 = 0x2001_0db8_0000_0000u128 << 64;

fn virtual_address(peer: u64) -> SocketAddr {
    SocketAddr::new(Ipv6Addr::from(PREFIX | u128::from(peer)).into(), 7777)
}

struct Partial {
    first: bool,
    data: Vec<u8>,
    arrived: Instant,
}

#[derive(Default)]
struct Reassembly(BTreeMap<(u64, u32), Partial>);

impl Reassembly {
    fn accept(
        &mut self,
        peer: u64,
        seq: u32,
        kind: u8,
        data: &[u8],
        now: Instant,
    ) -> Option<Vec<u8>> {
        if data.is_empty() || data.len() > PART {
            return None;
        }
        match kind {
            WHOLE => return Some(data.to_vec()),
            FIRST if data.len() == PART => {}
            LAST if data.len() <= MAX_UDP_PAYLOAD - PART => {}
            _ => return None,
        }
        let first = kind == FIRST;
        let key = (peer, seq);
        if let Some(prior) = self.0.remove(&key) {
            if prior.first == first {
                return None;
            }
            return Some(if first {
                [data, &prior.data].concat()
            } else {
                [&prior.data[..], data].concat()
            });
        }
        if self.0.len() < LIMIT {
            self.0.insert(
                key,
                Partial {
                    first,
                    data: data.to_owned(),
                    arrived: now,
                },
            );
        }
        None
    }
}

pub(crate) struct Tunnel {
    hop: Client,
    hello: Vec<u8>,
    host: bool,
    started: Instant,
    pulse: Instant,
    confirmed: bool,
    ready: bool,
    failure: Option<&'static str>,
    serial: u32,
    first: Option<Vec<u8>>,
    pieces: Reassembly,
    inbound: VecDeque<(SocketAddr, Vec<u8>)>,
}

impl Tunnel {
    pub fn host(pass: &HostPass, room: &Room, limit: u8) -> Result<Self, NetError> {
        let mut hello = vec![HOST, limit];
        hello.extend(pass.secret);
        hello.extend(room.token);
        Self::new(pass.address, room, hello)
    }

    pub fn guest(address: SocketAddr, room: &Room) -> Result<Self, NetError> {
        let mut hello = vec![GUEST];
        hello.extend(room.token);
        Self::new(address, room, hello)
    }

    fn new(address: SocketAddr, room: &Room, hello: Vec<u8>) -> Result<Self, NetError> {
        let hop = Client::connect(
            address,
            room.fingerprint,
            ClientOptions {
                alpn: ALPN.to_vec(),
                idle_timeout: if hello[0] == HOST {
                    super::HOST_IDLE
                } else {
                    super::IDLE
                },
                ..Default::default()
            },
        )?;
        let started = Instant::now();
        Ok(Self {
            hop,
            host: hello[0] == HOST,
            hello,
            started,
            pulse: started,
            confirmed: false,
            ready: false,
            failure: None,
            serial: 0,
            first: None,
            pieces: Reassembly::default(),
            inbound: VecDeque::new(),
        })
    }

    pub fn local(&self) -> SocketAddr {
        virtual_address(if self.host { 0 } else { 1 })
    }

    pub fn server() -> SocketAddr {
        virtual_address(0)
    }

    pub fn ready(&self) -> bool {
        self.ready && self.failure.is_none()
    }

    pub fn failure(&self) -> Option<&'static str> {
        self.failure
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.hop
            .next_deadline()
            .into_iter()
            .chain((self.host && self.ready).then(|| self.pulse + PULSE))
            .chain((!self.ready).then(|| self.started + WAIT))
            .min()
    }

    pub fn send(&mut self, data: &[u8], peer: SocketAddr) {
        if !self.ready {
            // Keep one Initial until the relay has admitted us.
            if self.first.is_none() && !self.host {
                self.first = Some(data.to_owned());
            }
            return;
        }
        let SocketAddr::V6(address) = peer else {
            return;
        };
        let id = u128::from(*address.ip()) as u64;
        if peer != virtual_address(id) || self.host == (id == 0) || data.len() > MAX_UDP_PAYLOAD {
            return;
        }
        self.serial = self.serial.wrapping_add(1);
        let mut packet = [0; HEADER + PART];
        packet[..8].copy_from_slice(&id.to_be_bytes());
        packet[8..12].copy_from_slice(&self.serial.to_be_bytes());
        for (n, part) in data.chunks(PART).enumerate() {
            packet[12] = if data.len() <= PART {
                WHOLE
            } else if n == 0 {
                FIRST
            } else {
                LAST
            };
            let size = HEADER + part.len();
            packet[HEADER..size].copy_from_slice(part);
            if !matches!(self.hop.send_datagram(&packet[..size]), Ok(true)) {
                break;
            }
        }
    }

    pub fn pump(&mut self) {
        let now = Instant::now();
        self.pieces
            .0
            .retain(|_, part| now.duration_since(part.arrived) < PULSE);
        for event in self.hop.poll() {
            match event {
                Event::Established => {
                    if self.hop.send_stream(0, &self.hello, true).is_err() {
                        self.failure =
                            Some("Relay handshake failed: check the host pass or invite");
                    }
                    self.hello.clear();
                }
                Event::Stream {
                    stream: 0,
                    data,
                    fin,
                } if !self.ready => {
                    if !data.is_empty() {
                        if self.confirmed || data != [READY] {
                            self.failure =
                                Some("Unexpected relay reply: check the host pass or invite");
                            return;
                        }
                        self.confirmed = true;
                    }
                    if fin && self.confirmed {
                        self.ready = true;
                        if let Some(packet) = self.first.take() {
                            self.send(&packet, Self::server());
                        }
                    }
                }
                Event::Datagram(packet) => {
                    if packet.len() <= HEADER || self.inbound.len() >= LIMIT {
                        continue;
                    }
                    let id = u64::from_be_bytes(packet[..8].try_into().unwrap());
                    if self.host == (id == 0) {
                        continue;
                    }
                    let serial = u32::from_be_bytes(packet[8..12].try_into().unwrap());
                    if let Some(bytes) =
                        self.pieces
                            .accept(id, serial, packet[12], &packet[HEADER..], now)
                    {
                        self.inbound.push_back((virtual_address(id), bytes));
                    }
                }
                Event::Closed { .. } => {
                    self.failure = Some(if self.ready {
                        "Relay disconnected: start a new room or ask the host for a new invite"
                    } else if self.host {
                        "Relay refused hosting: check the host pass and whether it is in use"
                    } else {
                        "Relay room unavailable: check the invite or try when a player leaves"
                    });
                }
                _ => self.failure = Some("Invalid relay reply: check the relay version"),
            }
        }
        if !self.ready && now.duration_since(self.started) >= WAIT {
            self.failure = Some("Relay did not respond: check the address and network");
        }
        if self.host && self.ready && now.duration_since(self.pulse) >= PULSE {
            let _ = self.hop.send_datagram(&[PING]);
            self.pulse = now;
        }
    }

    pub fn recv(&mut self, buf: &mut [u8]) -> Option<(usize, SocketAddr)> {
        let (peer, data) = self.inbound.pop_front()?;
        buf.get_mut(..data.len())?.copy_from_slice(&data);
        Some((data.len(), peer))
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        self.hop.close("Left room");
        self.hop.poll();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_bounded_and_scoped_to_the_sender() {
        let now = Instant::now();
        let mut pieces = Reassembly::default();
        let tail = vec![9; MAX_UDP_PAYLOAD - PART];
        let head = vec![4; PART];
        assert!(pieces.accept(1, 8, LAST, &tail, now).is_none());
        assert!(pieces.accept(2, 8, FIRST, &head, now).is_none());
        let joined = pieces.accept(1, 8, FIRST, &head, now).unwrap();
        assert_eq!(joined, [head.clone(), tail].concat());
        assert!(pieces.accept(2, 8, LAST, &head, now).is_none());
        for seq in 0..1024 {
            assert!(pieces.accept(3, seq, FIRST, &head, now).is_none());
        }
        assert_eq!(pieces.0.len(), LIMIT);
    }
}
