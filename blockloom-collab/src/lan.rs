//! Co-editing over Blockloom's LAN transport (blockloom-net's pinned QUIC),
//! on its own application protocol so a game guest can't reach it.
//!
//! The host shares its project; a guest connects with the invite, proves it
//! has the invite's secret, gets a snapshot, and from then on both sides
//! send their edits as Loro updates. The host passes each guest's updates on
//! to the other guests. Nothing blocks: call `poll` from the editor's loop.

use crate::{Incoming, Session, Step};
use blockloom_core::change::Change;
use blockloom_core::project::Project;
use blockloom_net::{
    Client, ClientOptions, Event, Fingerprint, Identity, PeerId, Server, ServerOptions,
};
use std::collections::BTreeMap;
use std::net::SocketAddr;

pub const EDIT_ALPN: &[u8] = b"blockloom-edit/1";
const STREAM: u64 = 0;
const MAX_FRAME: usize = 64 * 1024 * 1024;
const HELLO: u8 = 1;
const SNAPSHOT: u8 = 2;
const UPDATE: u8 = 3;
/// The host's Loro peer id; guests pick random ones.
const HOST_PEER: u64 = 1;

/// Where to connect and what to trust: the host's address, its
/// certificate fingerprint, and the secret that admits a guest.
#[derive(Clone, Debug)]
pub struct EditInvite {
    pub address: SocketAddr,
    pub fingerprint: Fingerprint,
    pub token: [u8; 32],
}

impl EditInvite {
    pub fn encode(&self) -> String {
        format!(
            "blockloom-edit/1|{}|{}|{}",
            self.address,
            self.fingerprint,
            hex(&self.token)
        )
    }

    pub fn decode(s: &str) -> Result<Self, String> {
        let p: Vec<_> = s.trim().split('|').collect();
        if p.len() != 4 || p[0] != "blockloom-edit/1" {
            return Err("Not an editing invite: ask the host to copy it again".into());
        }
        Ok(Self {
            address: p[1].parse().map_err(|_| "Invalid address in the invite")?,
            fingerprint: p[2]
                .parse()
                .map_err(|_| "Invalid certificate fingerprint in the invite")?,
            token: unhex(p[3])?,
        })
    }
}

fn hex(b: &[u8; 32]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Result<[u8; 32], String> {
    if s.len() != 64 || !s.is_ascii() {
        return Err("Invalid secret in the invite".into());
    }
    let mut b = [0; 32];
    for (i, v) in b.iter_mut().enumerate() {
        *v = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)
            .map_err(|_| "Invalid secret in the invite")?;
    }
    Ok(b)
}

fn secret() -> [u8; 32] {
    let mut out = [0; 32];
    out[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    out[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    out
}

fn frame(kind: u8, body: &[u8]) -> Result<Vec<u8>, String> {
    if body.len() + 1 > MAX_FRAME {
        return Err("Update exceeds the 64 MiB frame limit".into());
    }
    let mut out = ((body.len() + 1) as u32).to_le_bytes().to_vec();
    out.push(kind);
    out.extend_from_slice(body);
    Ok(out)
}

/// Splits a byte stream back into frames.
#[derive(Default)]
struct Frames {
    buf: Vec<u8>,
}

impl Frames {
    fn feed(&mut self, data: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, String> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            if self.buf.len() < 4 {
                return Ok(out);
            }
            let len = u32::from_le_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if len == 0 || len > MAX_FRAME {
                return Err("Malformed editing frame".into());
            }
            if self.buf.len() < 4 + len {
                return Ok(out);
            }
            let body: Vec<u8> = self.buf.drain(..4 + len).skip(4).collect();
            out.push((body[0], body[1..].to_vec()));
        }
    }
}

struct Guest {
    frames: Frames,
    admitted: bool,
}

#[derive(Debug)]
pub enum HostEvent {
    Joined(u64),
    Left(u64),
    /// A guest's edit, to apply to the host's project.
    Edit(Box<Incoming>),
}

/// The editor that shares its project.
pub struct EditHost {
    server: Server,
    session: Session,
    invite: EditInvite,
    guests: BTreeMap<PeerId, Guest>,
}

impl EditHost {
    /// Shares `project` on `bind`, a numeric address on the LAN (port 0 picks one).
    pub fn open(bind: SocketAddr, project: &Project) -> Result<Self, String> {
        let identity = Identity::generate(&["blockloom-edit"]).map_err(|e| e.to_string())?;
        let server = Server::bind_for(bind, &identity, ServerOptions::default(), EDIT_ALPN)
            .map_err(|e| format!("Couldn't open {bind} for editing: {e}"))?;
        let invite = EditInvite {
            address: server.local_addr(),
            fingerprint: identity.fingerprint(),
            token: secret(),
        };
        Ok(Self {
            server,
            session: Session::host(project, HOST_PEER),
            invite,
            guests: BTreeMap::new(),
        })
    }

    /// Share it privately: it admits whoever has it.
    pub fn invite(&self) -> String {
        self.invite.encode()
    }

    pub fn guests(&self) -> usize {
        self.guests.values().filter(|g| g.admitted).count()
    }

    pub fn project(&self) -> &Project {
        self.session.project()
    }

    /// Records the host's own edit and sends it to every guest.
    pub fn local_edit(&mut self, project: &Project) -> bool {
        self.local_step(project, Step::New)
    }

    /// [`EditHost::local_edit`], saying how it joins the host's undo history.
    pub fn local_step(&mut self, project: &Project, step: Step) -> bool {
        if !self.session.local_step(project, step) {
            return false;
        }
        self.flush();
        true
    }

    /// Undoes (`back`) or redoes the host's own last step and sends it.
    pub fn step(&mut self, back: bool) -> Result<Option<Change>, String> {
        let change = self.session.step(back)?;
        self.flush();
        Ok(change)
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    fn flush(&mut self) {
        if let Some(update) = self.session.outgoing() {
            self.broadcast(None, &update);
        }
    }

    fn broadcast(&mut self, except: Option<PeerId>, update: &[u8]) {
        let Ok(bytes) = frame(UPDATE, update) else {
            return;
        };
        let to: Vec<PeerId> = self
            .guests
            .iter()
            .filter(|(id, g)| g.admitted && Some(**id) != except)
            .map(|(id, _)| *id)
            .collect();
        for id in to {
            if self.server.send_stream(id, STREAM, &bytes, false).is_err() {
                self.server.kick(id, "Fell too far behind");
                self.guests.remove(&id);
            }
        }
    }

    pub fn poll(&mut self) -> Vec<HostEvent> {
        let mut out = Vec::new();
        for (id, event) in self.server.poll() {
            match event {
                Event::Established => {
                    self.guests.insert(
                        id,
                        Guest {
                            frames: Frames::default(),
                            admitted: false,
                        },
                    );
                }
                Event::Stream {
                    stream: STREAM,
                    data,
                    fin: false,
                } => {
                    if let Err(e) = self.receive(id, &data, &mut out) {
                        self.server.kick(id, &e);
                        if self.guests.remove(&id).is_some_and(|g| g.admitted) {
                            out.push(HostEvent::Left(id.0));
                        }
                    }
                }
                Event::Closed { .. } => {
                    if self.guests.remove(&id).is_some_and(|g| g.admitted) {
                        out.push(HostEvent::Left(id.0));
                    }
                }
                _ => {
                    self.server.kick(id, "Unexpected traffic");
                    self.guests.remove(&id);
                }
            }
        }
        out
    }

    fn receive(&mut self, id: PeerId, data: &[u8], out: &mut Vec<HostEvent>) -> Result<(), String> {
        let guest = self.guests.get_mut(&id).ok_or("Unknown guest")?;
        for (kind, body) in guest.frames.feed(data)? {
            let guest = self.guests.get_mut(&id).ok_or("Unknown guest")?;
            match (kind, guest.admitted) {
                (HELLO, false) if body == self.invite.token => {
                    guest.admitted = true;
                    let snapshot = frame(SNAPSHOT, &self.session.snapshot())?;
                    self.server
                        .send_stream(id, STREAM, &snapshot, false)
                        .map_err(|e| e.to_string())?;
                    out.push(HostEvent::Joined(id.0));
                }
                (HELLO, false) => return Err("Wrong invite secret".into()),
                (UPDATE, true) => {
                    let incoming = self.session.incoming(&body)?;
                    self.broadcast(Some(id), &body);
                    out.push(HostEvent::Edit(Box::new(incoming)));
                }
                _ => return Err("Unexpected editing frame".into()),
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub enum GuestEvent {
    /// Brings the guest's project to the shared one.
    Joined(Box<Change>),
    /// Someone's edit, to apply to the guest's project.
    Edit(Box<Incoming>),
    Closed(String),
}

/// An editor editing someone else's shared project.
pub struct EditGuest {
    client: Client,
    token: [u8; 32],
    frames: Frames,
    local: Project,
    session: Option<Session>,
}

impl EditGuest {
    /// `local` is this editor's copy of the project, if it has one: terrain
    /// and the open scene come from it.
    pub fn connect(invite: &str, local: &Project) -> Result<Self, String> {
        let invite = EditInvite::decode(invite)?;
        let opts = ClientOptions {
            alpn: EDIT_ALPN.to_vec(),
            ..ClientOptions::default()
        };
        let client =
            Client::connect(invite.address, invite.fingerprint, opts).map_err(|e| e.to_string())?;
        Ok(Self {
            client,
            token: invite.token,
            frames: Frames::default(),
            local: local.clone(),
            session: None,
        })
    }

    pub fn project(&self) -> Option<&Project> {
        self.session.as_ref().map(Session::project)
    }

    /// Records this editor's edit and sends it to the host.
    pub fn local_edit(&mut self, project: &Project) -> Result<bool, String> {
        self.local_step(project, Step::New)
    }

    /// [`EditGuest::local_edit`], saying how it joins this editor's undo history.
    pub fn local_step(&mut self, project: &Project, step: Step) -> Result<bool, String> {
        let Some(session) = &mut self.session else {
            return Ok(false);
        };
        if !session.local_step(project, step) {
            return Ok(false);
        }
        self.flush()?;
        Ok(true)
    }

    /// Undoes (`back`) or redoes this editor's own last step and sends it.
    pub fn step(&mut self, back: bool) -> Result<Option<Change>, String> {
        let Some(session) = &mut self.session else {
            return Ok(None);
        };
        let change = session.step(back)?;
        self.flush()?;
        Ok(change)
    }

    pub fn session(&self) -> Option<&Session> {
        self.session.as_ref()
    }

    fn flush(&mut self) -> Result<(), String> {
        if let Some(update) = self.session.as_mut().and_then(Session::outgoing) {
            self.client
                .send_stream(STREAM, &frame(UPDATE, &update)?, false)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn poll(&mut self) -> Vec<GuestEvent> {
        let mut out = Vec::new();
        for event in self.client.poll() {
            let result = match event {
                Event::Established => frame(HELLO, &self.token).and_then(|f| {
                    self.client
                        .send_stream(STREAM, &f, false)
                        .map_err(|e| e.to_string())
                }),
                Event::Stream {
                    stream: STREAM,
                    data,
                    fin: false,
                } => self.receive(&data, &mut out),
                Event::Closed { reason } => {
                    out.push(GuestEvent::Closed(reason));
                    Ok(())
                }
                _ => Err("Unexpected traffic from the host".into()),
            };
            if let Err(e) = result {
                self.client.close(&e);
                out.push(GuestEvent::Closed(e));
            }
        }
        out
    }

    fn receive(&mut self, data: &[u8], out: &mut Vec<GuestEvent>) -> Result<(), String> {
        for (kind, body) in self.frames.feed(data)? {
            match (kind, &mut self.session) {
                (SNAPSHOT, None) => {
                    let peer = uuid::Uuid::new_v4().as_u64_pair().0.max(HOST_PEER + 1);
                    let (session, change, _) = Session::join(&body, &self.local, peer)?;
                    self.session = Some(session);
                    out.push(GuestEvent::Joined(Box::new(change)));
                }
                (UPDATE, Some(session)) => {
                    out.push(GuestEvent::Edit(Box::new(session.incoming(&body)?)))
                }
                _ => return Err("Unexpected editing frame".into()),
            }
        }
        Ok(())
    }
}

/// One editor's side of co-editing, sharing or joined.
pub enum CoEdit {
    Host(Box<EditHost>),
    Guest(Box<EditGuest>),
}

/// What the editor does with [`CoEdit::poll`].
#[derive(Debug)]
pub enum CoEditEvent {
    /// Apply to the editor's project, outside its undo history.
    Apply(Box<Change>),
    /// Someone joined (`true`) or left.
    Peer(bool),
    /// The link is gone; the editor keeps its copy.
    Closed(String),
}

/// For the editor's status line and Share dialog.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct CoEditStatus {
    /// "host" or "guest".
    pub role: &'static str,
    /// The host's invite, for the Share dialog.
    pub invite: Option<String>,
    /// Others editing now.
    pub peers: usize,
    /// A guest has the shared project.
    pub joined: bool,
}

impl CoEdit {
    pub fn share(bind: SocketAddr, project: &Project) -> Result<Self, String> {
        EditHost::open(bind, project).map(|h| Self::Host(Box::new(h)))
    }

    pub fn join(invite: &str, local: &Project) -> Result<Self, String> {
        EditGuest::connect(invite, local).map(|g| Self::Guest(Box::new(g)))
    }

    fn session(&self) -> Option<&Session> {
        match self {
            Self::Host(h) => Some(h.session()),
            Self::Guest(g) => g.session(),
        }
    }

    pub fn status(&self) -> CoEditStatus {
        match self {
            Self::Host(h) => CoEditStatus {
                role: "host",
                invite: Some(h.invite()),
                peers: h.guests(),
                joined: true,
            },
            Self::Guest(g) => CoEditStatus {
                role: "guest",
                invite: None,
                peers: usize::from(g.session().is_some()),
                joined: g.session().is_some(),
            },
        }
    }

    pub fn local_step(&mut self, project: &Project, step: Step) -> Result<bool, String> {
        match self {
            Self::Host(h) => Ok(h.local_step(project, step)),
            Self::Guest(g) => g.local_step(project, step),
        }
    }

    pub fn can_step(&self, back: bool) -> bool {
        self.session()
            .is_some_and(|s| if back { s.can_undo() } else { s.can_redo() })
    }

    pub fn step(&mut self, back: bool) -> Result<Option<Change>, String> {
        match self {
            Self::Host(h) => h.step(back),
            Self::Guest(g) => g.step(back),
        }
    }

    pub fn poll(&mut self) -> Vec<CoEditEvent> {
        match self {
            Self::Host(h) => h
                .poll()
                .into_iter()
                .map(|e| match e {
                    HostEvent::Joined(_) => CoEditEvent::Peer(true),
                    HostEvent::Left(_) => CoEditEvent::Peer(false),
                    HostEvent::Edit(i) => CoEditEvent::Apply(Box::new(i.change)),
                })
                .collect(),
            Self::Guest(g) => g
                .poll()
                .into_iter()
                .map(|e| match e {
                    GuestEvent::Joined(c) => CoEditEvent::Apply(c),
                    GuestEvent::Edit(i) => CoEditEvent::Apply(Box::new(i.change)),
                    GuestEvent::Closed(why) => CoEditEvent::Closed(why),
                })
                .collect(),
        }
    }
}

// The editor keeps it behind its state's mutex.
const _: fn() = || {
    fn send<T: Send>() {}
    send::<CoEdit>();
};

/// This machine's LAN address, for a share that names no interface.
pub use blockloom_net::announce::lan_address;
