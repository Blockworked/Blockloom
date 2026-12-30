//! Two private seats on a dedicated, reliable QUIC stream.
//! The game installs a fresh baseline on each join and owns all action receipts.

use crate::game::{Invite, unicast};
use crate::{
    Client, ClientOptions, Event, Identity, LinkStats, PeerId, Server, ServerOptions,
    TransportStats,
};
use boring::memcmp;
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

const ALPN: &[u8] = b"blockloom-cohort/1";
const PREFIX: &str = "cohort/1|";
const STREAM: u64 = 0;
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
const KEEP_ALIVE: Duration = Duration::from_secs(1);
pub const MAX_FRAME: usize = 16 * 1024;
const MAX_BATCH: usize = 256 * 1024;
const MAX_MESSAGES: usize = 128;
const BAD_FRAME: &str = "Invalid or excessive cohort frames: reconnect with a matching player";
const BAD_INVITE: &str = "Invalid cohort invite: copy your current seat invite from the host";
const LOST: &str = "Cohort disconnected: reconnect with your current seat invite";

fn frame(data: &[u8]) -> Result<Vec<u8>, String> {
    if !(1..=MAX_FRAME).contains(&data.len()) {
        return Err("Invalid cohort message size: send between 1 and 16384 bytes".into());
    }
    let mut bytes = Vec::with_capacity(2 + data.len());
    bytes.extend((data.len() as u16).to_le_bytes());
    bytes.extend(data);
    Ok(bytes)
}

#[derive(Default)]
struct Inbox(Vec<u8>);

impl Inbox {
    fn append(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() > MAX_BATCH - self.0.len() {
            return Err(BAD_FRAME.into());
        }
        self.0.extend(data);
        Ok(())
    }

    fn drain(&mut self) -> Result<Vec<Vec<u8>>, String> {
        let mut frames = Vec::new();
        let mut remaining = self.0.as_slice();
        let mut count = 0;
        while let Some((size, body)) = remaining.split_first_chunk::<2>() {
            let len = usize::from(u16::from_le_bytes(*size));
            if len > MAX_FRAME {
                return Err(BAD_FRAME.into());
            }
            if body.len() < len {
                break;
            }
            count += 1;
            if count > MAX_MESSAGES {
                return Err(BAD_FRAME.into());
            }
            // A zero length keeps an idle lobby alive without producing game input.
            if len != 0 {
                frames.push(body[..len].to_vec());
            }
            remaining = &body[len..];
        }
        self.0.drain(..self.0.len() - remaining.len());
        Ok(frames)
    }
}

struct Peer {
    inbox: Inbox,
    deadline: Instant,
    sent_baseline: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum HostEvent {
    Joined(usize),
    Left(usize),
    Data(usize, Vec<u8>),
}

pub struct Host {
    server: Server,
    invites: [Invite; 2],
    peers: BTreeMap<PeerId, Peer>,
    owners: [Option<PeerId>; 2],
    reported: [Option<PeerId>; 2],
    // Transport IDs increase at connection creation. A delayed hello cannot reclaim a seat.
    latest: [PeerId; 2],
}

impl Host {
    pub fn open(
        bind: SocketAddr,
        build: [u8; 32],
        mut options: ServerOptions,
    ) -> Result<Self, String> {
        if !unicast(bind) {
            return Err("Invalid host address: bind to a specific local interface".into());
        }
        // Allow overlap while replaced connections drain. Only two peers can play.
        options.max_peers = options.max_peers.clamp(4, 8);
        let identity = Identity::generate(&["blockloom-cohort"]).map_err(|e| {
            format!("Cannot create a match identity ({e}): check system randomness")
        })?;
        let server = Server::bind_for(bind, &identity, options, ALPN)
            .map_err(|e| format!("Cannot host ({e}): check the interface and UDP port"))?;
        let invites = [crate::relay::random()?, crate::relay::random()?].map(|token| Invite {
            address: server.local_addr(),
            fingerprint: identity.fingerprint(),
            token,
            build,
            relay: None,
        });
        Ok(Self {
            server,
            invites,
            peers: BTreeMap::new(),
            owners: [None; 2],
            reported: [None; 2],
            latest: [PeerId(0); 2],
        })
    }

    /// A private bearer capability for seat 0 or 1 until this host closes.
    pub fn invite(&self, seat: usize) -> String {
        format!("{PREFIX}{}", self.invites[seat].encode())
    }

    pub fn stats(&self, seat: usize) -> Option<TransportStats> {
        let id = self.owners.get(seat).copied().flatten()?;
        self.server.peer_stats(id)
    }

    pub fn link_stats(&self) -> LinkStats {
        self.server.stats().link
    }

    /// Send the new seat's baseline first. Only the current owner may receive it.
    pub fn send(&mut self, seat: usize, data: &[u8]) -> Result<(), String> {
        let id = self.owners.get(seat).copied().flatten().ok_or(LOST)?;
        if self
            .server
            .send_stream(id, STREAM, &frame(data)?, false)
            .is_err()
        {
            self.retire(id, LOST);
            return Err(LOST.into());
        }
        self.peers.get_mut(&id).unwrap().sent_baseline = true;
        Ok(())
    }

    /// Disconnect the current owner. The seat's invitation remains valid.
    pub fn kick(&mut self, seat: usize) {
        if let Some(Some(id)) = self.owners.get(seat) {
            self.retire(*id, LOST);
        }
    }

    fn retire(&mut self, id: PeerId, reason: &str) {
        self.peers.remove(&id);
        if let Some(owner) = self.owners.iter_mut().find(|owner| **owner == Some(id)) {
            *owner = None;
        }
        self.server.kick(id, reason);
    }

    fn admit(&mut self, id: PeerId, hello: &[u8]) -> Result<(), String> {
        if hello.len() != 64 || hello[..32] != self.invites[0].build {
            return Err(BAD_INVITE.into());
        }
        let seat = self
            .invites
            .iter()
            .position(|invite| memcmp::eq(&invite.token, &hello[32..]))
            .ok_or(BAD_INVITE)?;
        if id <= self.latest[seat] {
            return Err(BAD_INVITE.into());
        }
        self.kick(seat);
        self.owners[seat] = Some(id);
        self.latest[seat] = id;
        Ok(())
    }

    fn receive(&mut self, id: PeerId, data: &mut [Vec<Vec<u8>>; 2]) -> Result<(), String> {
        let Some(peer) = self.peers.get_mut(&id) else {
            return Ok(());
        };
        let frames = peer.inbox.drain()?;
        if let Some(seat) = self.owners.iter().position(|owner| *owner == Some(id)) {
            if !peer.sent_baseline && !frames.is_empty() {
                return Err(BAD_FRAME.into());
            }
            data[seat] = frames;
            return Ok(());
        }
        if Instant::now() >= peer.deadline {
            return Err(BAD_INVITE.into());
        }
        match frames.as_slice() {
            [] => Ok(()),
            [hello] if peer.inbox.0.is_empty() => self.admit(id, hello),
            _ => Err(BAD_INVITE.into()),
        }
    }

    /// Report all membership changes before any input. A replacement drops
    /// the prior owner's entire batch and yields Left then Joined.
    pub fn poll(&mut self) -> Vec<HostEvent> {
        for (id, event) in self.server.poll() {
            match event {
                Event::Established => {
                    self.peers.insert(
                        id,
                        Peer {
                            inbox: Inbox::default(),
                            deadline: Instant::now() + HELLO_TIMEOUT,
                            sent_baseline: false,
                        },
                    );
                }
                Event::Stream {
                    stream: STREAM,
                    data,
                    fin: false,
                } => {
                    if let Some(peer) = self.peers.get_mut(&id)
                        && peer.inbox.append(&data).is_err()
                    {
                        self.retire(id, BAD_FRAME);
                    }
                }
                Event::Closed { .. } => self.retire(id, LOST),
                _ => self.retire(id, BAD_FRAME),
            }
        }
        let mut data = [Vec::new(), Vec::new()];
        for id in self.peers.keys().copied().collect::<Vec<_>>() {
            if let Err(reason) = self.receive(id, &mut data) {
                self.retire(id, &reason);
            }
        }
        let mut events = Vec::new();
        for (seat, frames) in data.iter_mut().enumerate() {
            if self.reported[seat] != self.owners[seat] {
                frames.clear();
                if self.reported[seat].is_some() {
                    events.push(HostEvent::Left(seat));
                }
                if self.owners[seat].is_some() {
                    events.push(HostEvent::Joined(seat));
                }
            }
        }
        self.reported = self.owners;
        for (seat, frames) in data.into_iter().enumerate() {
            events.extend(frames.into_iter().map(|body| HostEvent::Data(seat, body)));
        }
        events
    }
}

pub struct Guest {
    client: Client,
    hello: Vec<u8>,
    inbox: Inbox,
    ready: bool,
    closed: bool,
    last_send: Instant,
}

impl Guest {
    pub fn connect(
        invite: &str,
        build: [u8; 32],
        mut options: ClientOptions,
    ) -> Result<Self, String> {
        let code = invite.strip_prefix(PREFIX).ok_or(BAD_INVITE)?;
        let invite = Invite::decode(code).map_err(|_| BAD_INVITE)?;
        if invite.relay.is_some() {
            return Err(BAD_INVITE.into());
        }
        if invite.build != build {
            return Err("Cohort profiles differ: use the same game and player as the host".into());
        }
        options.alpn = ALPN.to_vec();
        let client = Client::connect(invite.address, invite.fingerprint, options)
            .map_err(|e| format!("Cannot join ({e}): check your network and seat invite"))?;
        Ok(Self {
            client,
            hello: frame(&[build, invite.token].concat())?,
            inbox: Inbox::default(),
            ready: false,
            closed: false,
            last_send: Instant::now(),
        })
    }

    pub fn stats(&self) -> TransportStats {
        self.client.stats()
    }

    pub fn link_stats(&self) -> LinkStats {
        self.client.link_stats()
    }

    fn receive(&mut self) -> Result<Vec<Vec<u8>>, String> {
        for event in self.client.poll() {
            match event {
                Event::Established => {
                    self.client
                        .send_stream(STREAM, &self.hello, false)
                        .map_err(|_| LOST)?;
                    self.last_send = Instant::now();
                }
                Event::Stream {
                    stream: STREAM,
                    data,
                    fin: false,
                } => self.inbox.append(&data)?,
                Event::Closed { .. } => return Err(LOST.into()),
                _ => return Err(BAD_FRAME.into()),
            }
        }
        if self.client.is_established() && self.last_send.elapsed() >= KEEP_ALIVE {
            self.client
                .send_stream(STREAM, &[0, 0], false)
                .map_err(|_| LOST)?;
            self.last_send = Instant::now();
        }
        let frames = self.inbox.drain()?;
        self.ready |= !frames.is_empty();
        Ok(frames)
    }

    pub fn poll(&mut self) -> Result<Vec<Vec<u8>>, String> {
        if self.closed {
            return Err(LOST.into());
        }
        let result = self.receive();
        if result.is_err() {
            self.closed = true;
            self.client.close(LOST);
        }
        result
    }

    /// The first message from the host must have arrived before sending input.
    pub fn send(&mut self, data: &[u8]) -> Result<(), String> {
        if self.closed {
            return Err(LOST.into());
        }
        if !self.ready {
            return Err("Waiting for a baseline: receive the host's first message".into());
        }
        if self
            .client
            .send_stream(STREAM, &frame(data)?, false)
            .is_err()
        {
            self.closed = true;
            self.client.close(LOST);
            return Err(LOST.into());
        }
        self.last_send = Instant::now();
        Ok(())
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        self.client.close(LOST);
        self.client.poll();
    }
}
