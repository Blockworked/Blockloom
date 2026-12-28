//! Bounded LAN sessions over the pinned native transport: guests get the
//! host's state and a player seat, and send that seat's input back.

use crate::relay::{HostPass, Room, Tunnel};
use crate::{Client, ClientOptions, Event, Fingerprint, Identity, PeerId, Server, ServerOptions};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const SCHEMA: u32 = 13;
/// Integrated games reserve seat 0. Dedicated hosts assign it to a guest.
pub const MAX_SEAT: u8 = 16;
/// Actions one input frame may carry, and how long each name may be.
pub const MAX_INPUTS: usize = 64;
pub const MAX_INPUT_NAME: usize = 64;
/// Largest analog magnitude accepted (mouse deltas run past 1).
pub const MAX_INPUT_VALUE: f32 = 10_000.0;
pub const MAX_FRAME: usize = 1024 * 1024;
pub const MAX_ACTORS: usize = 1024;
/// Plugin state records (a voxel section each) a snapshot may carry.
pub const MAX_REGIONS: usize = 16384;
pub const MAX_REGION: usize = 384 * 1024;
/// Aggregate plugin and tile data retained across acknowledged frames.
pub const MAX_REGION_BYTES: usize = 128 * 1024 * 1024;
const STREAM: u64 = 0;
const TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq)]
pub struct ActorState {
    pub id: String,
    pub template: String,
    /// Translation, quaternion (xyzw), scale, linear and angular velocity.
    pub pose: [f32; 16],
    /// Host tick of the latest spawn, teleport or respawn.
    pub reset_tick: u64,
    pub visible: bool,
    /// Host-provided presentation metadata; never executable guest code.
    pub appearance: Vec<u8>,
}

/// An independently usable part of one tick. Only snapshots change the roster.
#[derive(Debug)]
pub struct PoseBatch {
    pub epoch: u64,
    pub tick: u64,
    pub actors: Vec<PoseSample>,
}

#[derive(Debug)]
pub struct PoseSample {
    pub id: String,
    pub reset_tick: u64,
    pub pose: [f32; 16],
}

// Leave room for QUIC headers even on a 1200-byte path.
const POSE_BYTES: usize = 1150;

fn pose_datagrams(
    state: &Snapshot,
    previous: &Snapshot,
    stops: &mut BTreeMap<String, u64>,
) -> Vec<Vec<u8>> {
    stops.retain(|id, until| {
        state.epoch == previous.epoch && *until >= state.tick && state.actors.contains_key(id)
    });
    let mut packets = Vec::new();
    let mut packet = Vec::new();
    for (index, actor) in state.actors.values().enumerate() {
        if actor.pose[10..] == [0.; 6] {
            // Repeat a stop across the playback window before reverting to staggered refreshes.
            if state.epoch != previous.epoch
                || previous
                    .actors
                    .get(&actor.id)
                    .is_none_or(|old| old.pose != actor.pose || old.reset_tick != actor.reset_tick)
            {
                stops.insert(actor.id.clone(), state.tick.saturating_add(2));
            } else if state.tick % 6 != index as u64 % 6 && !stops.contains_key(&actor.id) {
                continue;
            }
        }
        let size = 2 + actor.id.len() + 8 + std::mem::size_of_val(&actor.pose);
        if packet.len() + size > POSE_BYTES {
            packets.push(std::mem::take(&mut packet));
        }
        if packet.is_empty() {
            packet.reserve(POSE_BYTES);
            packet.push(8);
            packet.extend(state.epoch.to_le_bytes());
            packet.extend(state.tick.to_le_bytes());
        }
        string(&mut packet, &actor.id).expect("validated actor id");
        packet.extend(actor.reset_tick.to_le_bytes());
        for n in actor.pose {
            packet.extend(n.to_le_bytes());
        }
    }
    if !packet.is_empty() {
        packets.push(packet);
    }
    packets
}

fn read_poses(packet: &[u8]) -> Result<PoseBatch, String> {
    let mut r = Reader(packet);
    if packet.len() > POSE_BYTES || r.byte()? != 8 {
        return Err("Invalid pose datagram".into());
    }
    let epoch = r.u64()?;
    let tick = r.u64()?;
    let mut actors = Vec::new();
    loop {
        let id = r.text()?;
        if id.is_empty() {
            return Err("Missing pose actor".into());
        }
        actors.push(PoseSample {
            id,
            reset_tick: r.u64()?,
            pose: r.pose()?,
        });
        if r.0.is_empty() {
            break;
        }
    }
    Ok(PoseBatch {
        epoch,
        tick,
        actors,
    })
}

/// One plugin state record, such as a voxel section, keyed `plugin/key`.
/// A guest gets a record again only when its revision or bytes change.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub revision: u64,
    pub data: Arc<[u8]>,
}

/// What a snapshot tells a seat's guest about its own player: the guest
/// tick of input the host had applied when it was taken, and the state of
/// that player's motor, opaque here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SeatState {
    pub input_tick: u64,
    /// Actor the motor belongs to, empty when the seat has none.
    pub actor: String,
    pub motor: Vec<u8>,
}

/// Bytes a seat's motor state may take.
pub const MAX_SEAT_MOTOR: usize = 4096;
/// Bytes one player's headset may take, either way.
pub const MAX_HEADSET: usize = 160;
/// Bytes the list of what players hold may take.
pub const MAX_HELD: usize = 32 * 1024;

/// One host tick of the players' headsets, by seat, opaque here. It goes
/// with the motion, so a missing one costs only its tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HeadsetBatch {
    pub epoch: u64,
    pub tick: u64,
    pub seats: Vec<(u8, Vec<u8>)>,
}

fn headset_datagrams(state: &Snapshot) -> Result<Vec<Vec<u8>>, String> {
    let mut packets = Vec::new();
    let mut packet: Vec<u8> = Vec::new();
    for (seat, bytes) in &state.headsets {
        if *seat > MAX_SEAT || bytes.is_empty() || bytes.len() > MAX_HEADSET {
            return Err("Invalid headset".into());
        }
        if packet.len() + 2 + bytes.len() > POSE_BYTES {
            packets.push(std::mem::take(&mut packet));
        }
        if packet.is_empty() {
            packet.push(9);
            packet.extend(state.epoch.to_le_bytes());
            packet.extend(state.tick.to_le_bytes());
        }
        packet.extend([*seat, bytes.len() as u8]);
        packet.extend(bytes);
    }
    if !packet.is_empty() {
        packets.push(packet);
    }
    Ok(packets)
}

fn read_headsets(packet: &[u8]) -> Result<HeadsetBatch, String> {
    let mut r = Reader(packet);
    if packet.len() > POSE_BYTES || r.byte()? != 9 {
        return Err("Invalid headset datagram".into());
    }
    let mut batch = HeadsetBatch {
        epoch: r.u64()?,
        tick: r.u64()?,
        seats: Vec::new(),
    };
    while !r.0.is_empty() {
        let (seat, n) = (r.byte()?, usize::from(r.byte()?));
        if seat > MAX_SEAT || n == 0 || n > MAX_HEADSET {
            return Err("Invalid headset".into());
        }
        batch.seats.push((seat, r.bytes(n)?.to_vec()));
    }
    Ok(batch)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub epoch: u64,
    pub tick: u64,
    pub game_ns: u64,
    pub paused: bool,
    pub dimension: u8,
    pub scene: String,
    pub actors: BTreeMap<String, ActorState>,
    pub regions: BTreeMap<String, Region>,
    /// Each seated guest's, sent whole in every frame.
    pub seats: BTreeMap<u8, SeatState>,
    /// What the players hold in VR, opaque here. Sent when it changes.
    pub held: Vec<u8>,
    /// The headsets of the players who have one on, this tick. Only
    /// datagrams carry them.
    pub headsets: BTreeMap<u8, Vec<u8>>,
}

/// One action as a guest's own devices read it, by its base name (`Jump`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActionInput {
    pub held: bool,
    pub value: f32,
    pub vector: [f32; 2],
}

/// Where a guest's camera looks, in radians about +Y: motors that move with
/// the camera, or turn the body with it, follow the guest's view, not the host's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ViewInput {
    pub yaw: Option<f32>,
    pub facing: Option<f32>,
}

/// A guest taking or leaving a seat, in the order it happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatChange {
    Joined(u8),
    Left(u8),
}

/// One fixed tick of a guest's own actions and view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputSample {
    pub actions: BTreeMap<String, ActionInput>,
    pub view: ViewInput,
    /// The guest's headset, opaque here and empty without one. Only a
    /// frame's newest tick carries it: poses are never the same twice, and an
    /// old one is no use.
    pub headset: Vec<u8>,
}

/// Ticks of input each frame repeats, so a lost datagram costs nothing.
pub const INPUT_HISTORY: usize = 8;
/// Ticks a host holds ahead of the one it applies; more and it catches up.
const INPUT_JITTER: usize = 4;
/// Ticks past the applied one a host accepts at all.
const INPUT_WINDOW: u64 = 120;

fn write_sample(out: &mut Vec<u8>, sample: &InputSample) -> Result<(), String> {
    if sample.actions.len() > MAX_INPUTS {
        return Err("Too many input actions".into());
    }
    out.extend((sample.actions.len() as u16).to_le_bytes());
    for (name, a) in &sample.actions {
        if name.is_empty() || name.len() > MAX_INPUT_NAME {
            return Err("Invalid input action name".into());
        }
        string(out, name)?;
        out.push(u8::from(a.held));
        for v in [a.value, a.vector[0], a.vector[1]] {
            if !v.is_finite() || v.abs() > MAX_INPUT_VALUE {
                return Err("Invalid input value".into());
            }
            out.extend(v.to_le_bytes());
        }
    }
    for v in [sample.view.yaw, sample.view.facing] {
        match v {
            Some(v) if v.is_finite() => {
                out.push(1);
                out.extend(v.to_le_bytes());
            }
            Some(_) => return Err("Invalid view angle".into()),
            None => out.push(0),
        }
    }
    Ok(())
}

/// A guest's newest tick and the ticks before it, newest first, with runs
/// of the same sample sent once: frame 5, unframed for a datagram.
fn input_body(epoch: u64, tick: u64, history: &[(u64, InputSample)]) -> Result<Vec<u8>, String> {
    let mut out = vec![5];
    out.extend(epoch.to_le_bytes());
    out.extend(tick.to_le_bytes());
    let mut runs: Vec<(u8, &InputSample)> = Vec::new();
    for (_, sample) in history.iter().rev().take(INPUT_HISTORY) {
        match runs.last_mut() {
            Some((n, last)) if last.actions == sample.actions && last.view == sample.view => {
                *n += 1;
            }
            _ => runs.push((1, sample)),
        }
    }
    out.push(runs.len() as u8);
    for (n, sample) in runs {
        out.push(n);
        write_sample(&mut out, sample)?;
    }
    let headset = history
        .last()
        .map_or(&[][..], |(_, newest)| &newest.headset);
    if headset.len() > MAX_HEADSET {
        return Err("Invalid headset".into());
    }
    out.push(headset.len() as u8);
    out.extend(headset);
    Ok(out)
}

fn read_angle(r: &mut Reader) -> Result<Option<f32>, String> {
    if !r.flag()? {
        return Ok(None);
    }
    let v = f32::from_le_bytes(r.bytes(4)?.try_into().unwrap());
    if !v.is_finite() {
        return Err("Invalid view angle".into());
    }
    Ok(Some(v.rem_euclid(std::f32::consts::TAU)))
}

fn read_sample(r: &mut Reader) -> Result<InputSample, String> {
    let n = u16::from_le_bytes(r.bytes(2)?.try_into().unwrap()) as usize;
    if n > MAX_INPUTS {
        return Err("Too many input actions".into());
    }
    let mut actions = BTreeMap::new();
    for _ in 0..n {
        let name = r.text()?;
        if name.is_empty() || name.len() > MAX_INPUT_NAME {
            return Err("Invalid input action name".into());
        }
        let held = r.flag()?;
        let mut v = [0f32; 3];
        for x in &mut v {
            *x = f32::from_le_bytes(r.bytes(4)?.try_into().unwrap());
            if !x.is_finite() || x.abs() > MAX_INPUT_VALUE {
                return Err("Invalid input value".into());
            }
        }
        let action = ActionInput {
            held,
            value: v[0],
            vector: [v[1], v[2]],
        };
        if actions.insert(name, action).is_some() {
            return Err("Duplicate input action".into());
        }
    }
    let view = ViewInput {
        yaw: read_angle(r)?,
        facing: read_angle(r)?,
    };
    Ok(InputSample {
        actions,
        view,
        ..Default::default()
    })
}

/// The ticks an input frame covers, newest first.
fn read_input(r: &mut Reader, epoch: u64) -> Result<Vec<(u64, InputSample)>, String> {
    let scene = r.u64()?;
    if scene < epoch {
        return Ok(Vec::new());
    }
    if scene != epoch {
        return Err("Invalid input scene".into());
    }
    let tick = r.u64()?;
    let runs = r.byte()? as usize;
    if runs == 0 || runs > INPUT_HISTORY || tick > u64::MAX - INPUT_WINDOW {
        return Err("Invalid input history".into());
    }
    let mut out = Vec::new();
    for _ in 0..runs {
        let n = r.byte()? as usize;
        let sample = read_sample(r)?;
        if n == 0 || out.len() + n > INPUT_HISTORY || (out.len() + n) as u64 > tick {
            return Err("Invalid input history".into());
        }
        for _ in 0..n {
            out.push((tick - out.len() as u64, sample.clone()));
        }
    }
    let n = usize::from(r.byte()?);
    if n > MAX_HEADSET {
        return Err("Invalid headset".into());
    }
    out[0].1.headset = r.bytes(n)?.to_vec();
    r.done()?;
    Ok(out)
}

#[derive(Clone, PartialEq, Eq)]
pub struct Invite {
    pub address: SocketAddr,
    pub fingerprint: Fingerprint,
    pub token: [u8; 32],
    pub build: [u8; 32],
    pub relay: Option<Room>,
}

pub(crate) fn unicast(address: SocketAddr) -> bool {
    let ip = address.ip().to_canonical();
    !ip.is_unspecified()
        && !ip.is_multicast()
        && !matches!(ip,std::net::IpAddr::V4(v) if v.is_broadcast())
}

impl Invite {
    pub fn encode(&self) -> String {
        if let Some(room) = &self.relay {
            return format!(
                "blockloom-relay/1|{}|{}|{}|{}|{}|{}",
                self.address,
                self.fingerprint,
                hex(&self.token),
                hex(&self.build),
                room.fingerprint,
                hex(&room.token)
            );
        }
        format!(
            "blockloom-lan/1|{}|{}|{}|{}",
            self.address,
            self.fingerprint,
            hex(&self.token),
            hex(&self.build)
        )
    }
    pub fn decode(s: &str) -> Result<Self, String> {
        if s.len() > 512 {
            return Err("Invite too long: use the complete invite from the host".into());
        }
        let p: Vec<_> = s.split('|').collect();
        let relay = match (p[0], p.len()) {
            ("blockloom-lan/1", 5) => None,
            ("blockloom-relay/1", 7) => Some(Room {
                fingerprint: p[5]
                    .parse()
                    .map_err(|_| "Invalid relay fingerprint: copy the invite again")?,
                token: unhex(p[6])?,
            }),
            _ => return Err("Invalid game invite: copy the current invite from the host".into()),
        };
        Ok(Self {
            address: p[1]
                .parse::<SocketAddr>()
                .ok()
                .filter(|addr| unicast(*addr) && addr.port() != 0)
                .ok_or("Invalid LAN address: use a specific host address and port")?,
            fingerprint: p[2]
                .parse()
                .map_err(|_| "Invalid certificate fingerprint")?,
            token: unhex(p[3])?,
            build: unhex(p[4])?,
            relay,
        })
    }
}

pub(crate) fn hex(b: &[u8; 32]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
pub(crate) fn unhex(s: &str) -> Result<[u8; 32], String> {
    if s.len() != 64 || !s.is_ascii() {
        return Err("Expected 64 hex digits".into());
    }
    let mut b = [0; 32];
    for (i, v) in b.iter_mut().enumerate() {
        *v = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).map_err(|_| "Invalid hex")?;
    }
    Ok(b)
}

/// Includes content bytes and the caller's engine compatibility identifier.
pub fn build_hash(content: &[u8]) -> [u8; 32] {
    ring::digest::digest(&ring::digest::SHA256, content)
        .as_ref()
        .try_into()
        .unwrap()
}

#[derive(Default)]
struct Framer {
    pending: Vec<u8>,
}
impl Framer {
    fn feed(&mut self, mut data: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        // A receive can finish a full frame and include bytes from the next.
        let mut frames = vec![];
        while !data.is_empty() {
            if self.pending.len() < 4 {
                let count = (4 - self.pending.len()).min(data.len());
                self.pending.extend_from_slice(&data[..count]);
                data = &data[count..];
                if self.pending.len() < 4 {
                    break;
                }
            }
            let len = u32::from_le_bytes(self.pending[..4].try_into().unwrap()) as usize;
            if len == 0 || len > MAX_FRAME {
                return Err("Invalid frame length".into());
            }
            let count = (len + 4 - self.pending.len()).min(data.len());
            self.pending.extend_from_slice(&data[..count]);
            data = &data[count..];
            if self.pending.len() == len + 4 {
                frames.push(self.pending[4..].to_vec());
                self.pending.clear();
            }
        }
        Ok(frames)
    }
}
fn framed(body: Vec<u8>) -> Result<Vec<u8>, String> {
    if body.len() > MAX_FRAME {
        return Err("Snapshot exceeds 1 MiB limit".into());
    }
    let mut out = (body.len() as u32).to_le_bytes().to_vec();
    out.extend(body);
    Ok(out)
}
fn string(out: &mut Vec<u8>, s: &str) -> Result<(), String> {
    if s.len() > 256 {
        return Err("Identifier exceeds 256 bytes".into());
    }
    out.extend((s.len() as u16).to_le_bytes());
    out.extend(s.as_bytes());
    Ok(())
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err("Truncated frame".into());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.bytes(1)?[0])
    }
    fn flag(&mut self) -> Result<bool, String> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("Invalid flag".into()),
        }
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn text(&mut self) -> Result<String, String> {
        let n = u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()) as usize;
        if n > 256 {
            return Err("Identifier too long".into());
        }
        String::from_utf8(self.bytes(n)?.to_vec()).map_err(|_| "Invalid UTF-8".into())
    }
    fn pose(&mut self) -> Result<[f32; 16], String> {
        let mut pose = [0.; 16];
        for v in &mut pose {
            *v = f32::from_le_bytes(self.bytes(4)?.try_into().unwrap());
            if !v.is_finite() {
                return Err("Invalid pose".into());
            }
        }
        Ok(pose)
    }
    fn done(&self) -> Result<(), String> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err("Trailing bytes".into())
        }
    }
}

fn check_regions(regions: &BTreeMap<String, Region>) -> Result<(), String> {
    if regions.len() > MAX_REGIONS {
        return Err("Too many replicated regions: reduce the number of active sections".into());
    }
    let mut remaining = MAX_REGION_BYTES;
    for r in regions.values() {
        remaining = remaining
            .checked_sub(r.data.len())
            .ok_or("Replicated regions exceed 128 MiB: reduce active plugin and tile data")?;
    }
    Ok(())
}

fn state_frame(
    seq: u64,
    base: Option<(u64, &Snapshot)>,
    next: &Snapshot,
) -> Result<Vec<u8>, String> {
    check_regions(&next.regions)?;
    encode_state(seq, base, next, &next.regions)
}

fn encode_state(
    seq: u64,
    base: Option<(u64, &Snapshot)>,
    next: &Snapshot,
    regions: &BTreeMap<String, Region>,
) -> Result<Vec<u8>, String> {
    if next.actors.len() > MAX_ACTORS || next.dimension > 1 {
        return Err("Unsupported snapshot size or dimension".into());
    }
    let mut out = vec![2];
    out.extend(seq.to_le_bytes());
    out.extend(base.map_or(0, |b| b.0).to_le_bytes());
    for n in [next.epoch, next.tick, next.game_ns] {
        out.extend(n.to_le_bytes());
    }
    out.push(u8::from(next.paused));
    out.push(next.dimension);
    string(&mut out, &next.scene)?;
    let changed: Vec<_> = next
        .actors
        .values()
        .filter(|a| base.is_none_or(|(_, s)| s.actors.get(&a.id) != Some(a)))
        .collect();
    out.extend((changed.len() as u32).to_le_bytes());
    for a in changed {
        if next.actors.get(&a.id) != Some(a) || a.id.is_empty() {
            return Err("Invalid actor identity".into());
        }
        string(&mut out, &a.id)?;
        string(&mut out, &a.template)?;
        out.push(u8::from(a.visible));
        out.extend(a.reset_tick.to_le_bytes());
        for n in a.pose {
            if !n.is_finite() {
                return Err("Non-finite actor pose".into());
            }
            out.extend(n.to_le_bytes());
        }
        if a.appearance.len() > 32768 {
            return Err("Appearance too large".into());
        }
        out.extend((a.appearance.len() as u32).to_le_bytes());
        out.extend(&a.appearance);
        if out.len() > MAX_FRAME {
            return Err("Actor data exceeds 1 MiB: reduce the active roster".into());
        }
    }
    let removed: Vec<_> = base
        .map(|(_, s)| {
            s.actors
                .keys()
                .filter(|id| !next.actors.contains_key(*id))
                .collect()
        })
        .unwrap_or_default();
    out.extend((removed.len() as u32).to_le_bytes());
    for id in removed {
        string(&mut out, id)?;
    }
    let base_regions = base.map(|(_, s)| &s.regions);
    let changed: Vec<_> = regions
        .iter()
        .filter(|(k, r)| base_regions.is_none_or(|b| b.get(*k) != Some(r)))
        .collect();
    out.extend((changed.len() as u32).to_le_bytes());
    for (key, region) in changed {
        if key.is_empty() || region.data.len() > MAX_REGION {
            return Err("Invalid plugin region".into());
        }
        string(&mut out, key)?;
        out.extend(region.revision.to_le_bytes());
        out.extend((region.data.len() as u32).to_le_bytes());
        out.extend(region.data.iter());
    }
    let removed: Vec<_> = base_regions
        .map(|b| b.keys().filter(|k| !regions.contains_key(*k)).collect())
        .unwrap_or_default();
    out.extend((removed.len() as u32).to_le_bytes());
    for key in removed {
        string(&mut out, key)?;
    }
    if next.seats.len() > usize::from(MAX_SEAT) {
        return Err("Too many seats".into());
    }
    out.push(next.seats.len() as u8);
    for (seat, state) in &next.seats {
        if *seat > MAX_SEAT || state.motor.len() > MAX_SEAT_MOTOR {
            return Err("Invalid seat state".into());
        }
        out.push(*seat);
        out.extend(state.input_tick.to_le_bytes());
        string(&mut out, &state.actor)?;
        out.extend((state.motor.len() as u16).to_le_bytes());
        out.extend(&state.motor);
    }
    if next.held.len() > MAX_HELD {
        return Err("Too much is held".into());
    }
    let news = base.is_none_or(|(_, s)| s.held != next.held);
    out.push(u8::from(news));
    if news {
        out.extend((next.held.len() as u32).to_le_bytes());
        out.extend(&next.held);
    }
    framed(out)
}

/// What a guest gets next from `base`: `latest`, or as many of its changed
/// regions as fit `budget` bytes when they don't all fit one frame. Later
/// frames carry the rest.
fn stage(base: Option<&Snapshot>, latest: &Arc<Snapshot>, budget: usize) -> Arc<Snapshot> {
    let mut regions = base.map(|b| b.regions.clone()).unwrap_or_default();
    regions.retain(|k, _| latest.regions.contains_key(k));
    let mut used = 0;
    for (key, region) in &latest.regions {
        if regions.get(key) == Some(region) {
            continue;
        }
        let cost = key.len() + region.data.len() + 16;
        if used > 0 && used + cost > budget {
            return Arc::new(Snapshot {
                regions,
                ..(**latest).clone()
            });
        }
        used += cost;
        regions.insert(key.clone(), region.clone());
    }
    latest.clone()
}

/// Finish a large join even when a low-sorting region changes every tick.
#[derive(Default)]
struct Transfer(Option<(Arc<Snapshot>, usize)>);

impl Transfer {
    fn frame(
        &mut self,
        seq: u64,
        base: Option<(u64, &Snapshot)>,
        latest: &Arc<Snapshot>,
        budget: usize,
    ) -> Result<(Arc<Snapshot>, Vec<u8>), String> {
        let (source, limit) = self
            .0
            .take()
            .filter(|(s, _)| s.epoch == latest.epoch)
            .unwrap_or_else(|| (latest.clone(), budget));
        let mut target = stage(base.map(|(_, s)| s), &source, limit);
        // A long list of removals can exceed a frame even when the new baseline fits.
        let bytes = match state_frame(seq, base, &target) {
            Err(_) if base.is_some() => {
                target = stage(None, &source, limit);
                state_frame(seq, None, &target)?
            }
            other => other?,
        };
        if !Arc::ptr_eq(&target, &source) {
            self.0 = Some((source, limit));
        }
        Ok((target, bytes))
    }
}

fn apply_state(body: &[u8], old_seq: u64, old: &Snapshot) -> Result<(u64, Snapshot), String> {
    let mut r = Reader(body);
    if r.byte()? != 2 {
        return Err("Expected state frame".into());
    }
    let seq = r.u64()?;
    let base = r.u64()?;
    if seq <= old_seq || (base != 0 && base != old_seq) {
        return Err("Invalid state sequence".into());
    }
    let epoch = r.u64()?;
    let tick = r.u64()?;
    let game_ns = r.u64()?;
    let paused = r.flag()?;
    let dimension = r.byte()?;
    if dimension > 1 || (base != 0 && epoch != old.epoch) || (epoch, tick) < (old.epoch, old.tick) {
        return Err("Invalid scene epoch".into());
    }
    let scene = r.text()?;
    if old_seq != 0 && epoch == old.epoch && (scene != old.scene || dimension != old.dimension) {
        return Err("Scene changes require a new epoch".into());
    }
    let mut actors = if base == 0 {
        BTreeMap::new()
    } else {
        old.actors.clone()
    };
    let n = r.u32()? as usize;
    if n > MAX_ACTORS {
        return Err("Too many actors".into());
    }
    let mut ids = std::collections::BTreeSet::new();
    for _ in 0..n {
        let id = r.text()?;
        if id.is_empty() || !ids.insert(id.clone()) {
            return Err("Duplicate actor".into());
        }
        let template = r.text()?;
        let visible = r.flag()?;
        let reset_tick = r.u64()?;
        let pose = r.pose()?;
        let len = r.u32()? as usize;
        if len > 32768 {
            return Err("Appearance too large".into());
        }
        let appearance = r.bytes(len)?.to_vec();
        actors.insert(
            id.clone(),
            ActorState {
                id,
                template,
                pose,
                reset_tick,
                visible,
                appearance,
            },
        );
    }
    let n = r.u32()? as usize;
    if n > MAX_ACTORS {
        return Err("Too many removals".into());
    }
    for _ in 0..n {
        let id = r.text()?;
        if ids.contains(&id) || actors.remove(&id).is_none() {
            return Err("Invalid removal".into());
        }
    }
    let mut regions = if base == 0 {
        BTreeMap::new()
    } else {
        old.regions.clone()
    };
    let n = r.u32()? as usize;
    if n > MAX_REGIONS {
        return Err("Too many plugin regions".into());
    }
    let mut keys = std::collections::BTreeSet::new();
    for _ in 0..n {
        let key = r.text()?;
        if key.is_empty() || !keys.insert(key.clone()) {
            return Err("Duplicate plugin region".into());
        }
        let revision = r.u64()?;
        let len = r.u32()? as usize;
        if len > MAX_REGION {
            return Err("Plugin region too large".into());
        }
        let data: Arc<[u8]> = r.bytes(len)?.into();
        regions.insert(key, Region { revision, data });
    }
    let n = r.u32()? as usize;
    if n > MAX_REGIONS {
        return Err("Too many region removals".into());
    }
    for _ in 0..n {
        let key = r.text()?;
        if keys.contains(&key) || regions.remove(&key).is_none() {
            return Err("Invalid region removal".into());
        }
    }
    let mut seats = BTreeMap::new();
    let n = r.byte()?;
    if n > MAX_SEAT {
        return Err("Too many seats".into());
    }
    for _ in 0..n {
        let seat = r.byte()?;
        let input_tick = r.u64()?;
        let actor = r.text()?;
        let len = u16::from_le_bytes(r.bytes(2)?.try_into().unwrap()) as usize;
        if seat > MAX_SEAT || len > MAX_SEAT_MOTOR {
            return Err("Invalid seat state".into());
        }
        let motor = r.bytes(len)?.to_vec();
        if seats
            .insert(
                seat,
                SeatState {
                    input_tick,
                    actor,
                    motor,
                },
            )
            .is_some()
        {
            return Err("Duplicate seat".into());
        }
    }
    let held = if r.flag()? {
        let n = r.u32()? as usize;
        if n > MAX_HELD {
            return Err("Too much is held".into());
        }
        r.bytes(n)?.to_vec()
    } else if base == 0 {
        return Err("Missing held state: request a complete baseline".into());
    } else {
        old.held.clone()
    };
    r.done()?;
    check_regions(&regions)?;
    if actors.len() > MAX_ACTORS {
        return Err("Too many actors".into());
    }
    Ok((
        seq,
        Snapshot {
            epoch,
            tick,
            game_ns,
            paused,
            dimension,
            scene,
            actors,
            regions,
            seats,
            held,
            ..Default::default()
        },
    ))
}

struct Guest {
    frames: Framer,
    admitted: bool,
    /// Frames sent to this guest, which number its sequence.
    sent: u64,
    acked: Option<(u64, Arc<Snapshot>)>,
    flight: Option<(u64, Arc<Snapshot>)>,
    transfer: Transfer,
    deadline: Instant,
    seat: Option<u8>,
    /// Ticks of input that came ahead of the one applied.
    pending: BTreeMap<u64, InputSample>,
    /// The guest tick last applied, 0 before any.
    applied: u64,
    input: InputSample,
}

/// Attaches to a running authority; publishing state never mutates the world.
pub struct LanHost {
    first_seat: u8,
    server: Server,
    invite: Invite,
    guests: BTreeMap<PeerId, Guest>,
    latest: Arc<Snapshot>,
    stops: BTreeMap<String, u64>,
    /// Bytes of regions a frame may carry beside the actors.
    region_budget: usize,
    closing: bool,
    locked: bool,
    changes: Vec<SeatChange>,
}

/// Checks a state the host is about to publish; answers what a frame may
/// spend on regions beside its actors.
fn check(state: &Snapshot) -> Result<usize, String> {
    check_regions(&state.regions)?;
    let actors = encode_state(1, None, state, &BTreeMap::new())?;
    let largest = state.regions.iter().map(|(k, r)| {
        if k.is_empty() || k.len() > 256 || r.data.len() > MAX_REGION {
            None
        } else {
            Some(k.len() + r.data.len() + 16)
        }
    });
    let mut most = 0;
    for cost in largest {
        most = most.max(cost.ok_or("Invalid plugin region")?);
    }
    let budget = MAX_FRAME.saturating_sub(actors.len() + 64);
    if most > budget {
        return Err("Actors leave no room for a plugin region in one frame".into());
    }
    Ok(budget)
}
impl LanHost {
    pub fn dedicated(
        bind: SocketAddr,
        build: [u8; 32],
        initial: Snapshot,
        opts: ServerOptions,
    ) -> Result<Self, String> {
        let mut host = Self::open(bind, build, initial, opts)?;
        host.first_seat = 0;
        Ok(host)
    }

    pub fn open(
        bind: SocketAddr,
        build: [u8; 32],
        initial: Snapshot,
        opts: ServerOptions,
    ) -> Result<Self, String> {
        Self::create(bind, None, build, initial, opts)
    }

    pub fn relayed(
        pass: &HostPass,
        build: [u8; 32],
        initial: Snapshot,
        opts: ServerOptions,
    ) -> Result<Self, String> {
        Self::create(pass.address, Some(pass), build, initial, opts)
    }

    pub fn dedicated_relay(
        pass: &HostPass,
        build: [u8; 32],
        initial: Snapshot,
        opts: ServerOptions,
    ) -> Result<Self, String> {
        let mut host = Self::relayed(pass, build, initial, opts)?;
        host.first_seat = 0;
        Ok(host)
    }

    pub fn ready(&self) -> bool {
        self.server.tunnel().is_none_or(Tunnel::ready)
    }

    pub fn relay_error(&self) -> Option<&'static str> {
        self.server.tunnel()?.failure()
    }

    fn create(
        bind: SocketAddr,
        pass: Option<&HostPass>,
        build: [u8; 32],
        initial: Snapshot,
        opts: ServerOptions,
    ) -> Result<Self, String> {
        if !unicast(bind) {
            return Err("Select a specific LAN interface address".into());
        }
        if !(1..=16).contains(&opts.max_peers) {
            return Err("Guest limit must be 1 to 16".into());
        }
        let region_budget = check(&initial)?;
        let id = Identity::generate(&["blockloom-lan"]).map_err(|e| e.to_string())?;
        let (server, address, relay) = if let Some(pass) = pass {
            let room = Room {
                fingerprint: pass.fingerprint,
                token: crate::relay::random()?,
            };
            let tunnel =
                Tunnel::host(pass, &room, opts.max_peers as u8).map_err(|e| e.to_string())?;
            (
                Server::relayed(tunnel, &id, opts).map_err(|e| e.to_string())?,
                pass.address,
                Some(room),
            )
        } else {
            let server = Server::bind(bind, &id, opts).map_err(|e| e.to_string())?;
            let address = server.local_addr();
            (server, address, None)
        };
        let mut token = [0; 32];
        SystemRandom::new()
            .fill(&mut token)
            .map_err(|_| "Randomness unavailable")?;
        let invite = Invite {
            address,
            relay,
            fingerprint: id.fingerprint(),
            token,
            build,
        };
        Ok(Self {
            first_seat: 1,
            server,
            invite,
            guests: BTreeMap::new(),
            latest: Arc::new(initial),
            stops: BTreeMap::new(),
            region_budget,
            closing: false,
            locked: false,
            changes: Vec::new(),
        })
    }
    pub fn invite(&self) -> &Invite {
        &self.invite
    }
    pub fn locked(&self) -> bool {
        self.locked
    }
    /// Admission is checked at the hello, even on a connection established before locking.
    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
    }
    pub fn guests(&self) -> Vec<u64> {
        self.guests
            .iter()
            .filter(|(_, g)| g.admitted)
            .map(|(id, _)| id.0)
            .collect()
    }
    /// QUIC counters for a connected guest, from the host's side.
    pub fn peer_stats(&self, id: u64) -> Option<crate::TransportStats> {
        self.server.peer_stats(PeerId(id))
    }
    /// Sequence, delta base and authority tick waiting for this peer's ACK.
    pub fn snapshot_flight(&self, peer: u64) -> Option<(u64, u64, u64)> {
        let guest = self.guests.get(&PeerId(peer))?;
        let (sequence, sent) = guest.flight.as_ref()?;
        let base = guest
            .acked
            .as_ref()
            .filter(|(_, prior)| prior.epoch == sent.epoch)
            .map_or(0, |(seq, _)| *seq);
        Some((*sequence, base, sent.tick))
    }
    /// The last published pose, independent of any guest's acknowledgement.
    pub fn last_actor(&self, id: &str) -> Option<&ActorState> {
        self.latest.actors.get(id)
    }
    /// Each seated guest's id and seat.
    pub fn seats(&self) -> Vec<(u64, u8)> {
        self.guests
            .iter()
            .filter_map(|(id, g)| Some((id.0, g.seat?)))
            .collect()
    }
    fn seated(&mut self, seat: u8) -> Option<&mut Guest> {
        self.guests.values_mut().find(|g| g.seat == Some(seat))
    }
    /// The actions the guest in `seat` held on the tick last applied, empty
    /// until it sends any.
    pub fn input(&self, seat: u8) -> Option<&BTreeMap<String, ActionInput>> {
        self.guests
            .values()
            .find(|g| g.seat == Some(seat))
            .map(|g| &g.input.actions)
    }
    /// Where a seat's guest said its camera looked on the tick last applied.
    pub fn view(&self, seat: u8) -> Option<ViewInput> {
        self.guests
            .values()
            .find(|g| g.seat == Some(seat))
            .map(|g| g.input.view)
    }
    /// The headset of a seat's guest on the tick last applied, empty for a
    /// guest who never had one on.
    pub fn headset(&self, seat: u8) -> &[u8] {
        self.guests
            .values()
            .find(|g| g.seat == Some(seat))
            .map_or(&[], |g| &g.input.headset)
    }
    /// The guest tick `seat` last applied, which a snapshot reports back so
    /// the guest can replay what came after.
    pub fn input_tick(&self, seat: u8) -> u64 {
        self.guests
            .values()
            .find(|g| g.seat == Some(seat))
            .map_or(0, |g| g.applied)
    }
    /// Takes `seat`'s input for one host tick, oldest first: usually one
    /// guest tick, none when the next hasn't come (the last one holds), and
    /// one more while the guest is too far ahead.
    pub fn step_input(&mut self, seat: u8) -> Vec<InputSample> {
        let Some(g) = self.seated(seat) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut take = |g: &mut Guest| {
            // A gap the history couldn't fill is skipped, not waited on.
            if let Some((tick, mut sample)) = g.pending.pop_first() {
                g.applied = tick;
                if sample.headset.is_empty() {
                    // Its own frame was lost: the last one holds.
                    sample.headset = std::mem::take(&mut g.input.headset);
                }
                g.input = sample.clone();
                out.push(sample);
            }
        };
        take(g);
        if g.pending.len() > INPUT_JITTER {
            take(g);
        }
        out
    }
    /// Sends every seated guest one tick's effects, opaque to this layer, in
    /// order on the reliable stream. A guest that can't keep up is dropped.
    pub fn publish_effects(&mut self, tick: u64, effects: &[u8]) -> Result<(), String> {
        self.send_effects(None, tick, effects)
    }
    /// Replay public display state to the newly admitted seat only.
    pub fn catch_up_seat(&mut self, seat: u8, effects: &[u8]) -> Result<(), String> {
        self.send_effects(Some(seat), self.latest.tick, effects)
    }
    fn send_effects(&mut self, seat: Option<u8>, tick: u64, effects: &[u8]) -> Result<(), String> {
        let mut body = vec![7];
        body.extend(self.latest.epoch.to_le_bytes());
        body.extend(tick.to_le_bytes());
        body.extend(effects);
        let bytes = framed(body)?;
        let seated: Vec<PeerId> = self
            .guests
            .iter()
            .filter(|(_, g)| g.seat.is_some() && (seat.is_none() || g.seat == seat))
            .map(|(id, _)| *id)
            .collect();
        for id in seated {
            if self.server.send_stream(id, STREAM, &bytes, false).is_err() {
                self.server.kick(id, "Guest fell behind");
                self.drop_guest(id);
            }
        }
        Ok(())
    }
    /// Seats taken and left since the last call.
    pub fn take_seat_changes(&mut self) -> Vec<SeatChange> {
        std::mem::take(&mut self.changes)
    }
    fn drop_guest(&mut self, id: PeerId) {
        if let Some(seat) = self.guests.remove(&id).and_then(|g| g.seat) {
            self.changes.push(SeatChange::Left(seat));
        }
    }
    pub fn publish(&mut self, state: Snapshot) -> Result<(), String> {
        if state.epoch < self.latest.epoch
            || (state.epoch == self.latest.epoch && state.tick < self.latest.tick)
        {
            return Err("Authority moved backwards".into());
        }
        if state.epoch == self.latest.epoch
            && (state.scene != self.latest.scene || state.dimension != self.latest.dimension)
        {
            return Err("Scene changes require a new epoch".into());
        }
        let budget = check(&state)?;
        if state.epoch != self.latest.epoch {
            for guest in self.guests.values_mut() {
                guest.pending.clear();
                guest.applied = 0;
                guest.input = InputSample::default();
            }
        }
        // Motion never waits for an acknowledgement or consumes stream space.
        if self.guests.values().any(|g| g.admitted) {
            let mut packets = headset_datagrams(&state)?;
            packets.extend(pose_datagrams(&state, &self.latest, &mut self.stops));
            for (&id, guest) in &self.guests {
                if guest.admitted && !packets.is_empty() {
                    self.server.replace_datagrams(id, &packets, state.tick);
                }
            }
        }
        if *self.latest != state {
            self.region_budget = budget;
            self.latest = Arc::new(state);
        }
        Ok(())
    }
    pub fn kick(&mut self, id: u64) {
        self.server.kick(PeerId(id), "Guest removed");
        self.drop_guest(PeerId(id));
    }
    pub fn close(&mut self) {
        self.closing = true;
        let ids: Vec<_> = self.guests.keys().copied().collect();
        for id in ids {
            self.server.kick(id, "LAN closed");
            self.drop_guest(id);
        }
        self.server.poll();
    }
    pub fn is_drained(&self) -> bool {
        self.server.peer_count() == 0
    }
    pub fn poll(&mut self) {
        for (id, event) in self.server.poll() {
            let result = match event {
                Event::Established if !self.closing => {
                    self.guests.insert(
                        id,
                        Guest {
                            frames: Framer::default(),
                            admitted: false,
                            sent: 0,
                            acked: None,
                            flight: None,
                            transfer: Transfer::default(),
                            deadline: Instant::now() + TIMEOUT,
                            seat: None,
                            pending: BTreeMap::new(),
                            applied: 0,
                            input: InputSample::default(),
                        },
                    );
                    Ok(())
                }
                Event::Closed { .. } => {
                    self.drop_guest(id);
                    Ok(())
                }
                Event::Stream {
                    stream: STREAM,
                    data,
                    fin: false,
                } if !self.closing => self.receive(id, &data),
                Event::Datagram(data) if !self.closing => self.receive_datagram(id, &data),
                _ => Err("Unexpected guest traffic".into()),
            };
            if let Err(e) = result {
                self.server.kick(id, &e);
                self.drop_guest(id);
            }
        }
        let mut failed = vec![];
        for (id, g) in &mut self.guests {
            if Instant::now() > g.deadline {
                failed.push(*id);
                continue;
            }
            if !g.admitted
                || g.flight.is_some()
                || g.acked
                    .as_ref()
                    .is_some_and(|(_, s)| Arc::ptr_eq(s, &self.latest))
            {
                continue;
            }
            let base = g
                .acked
                .as_ref()
                .filter(|(_, s)| s.epoch == self.latest.epoch)
                .map(|(seq, s)| (*seq, s.as_ref()));
            let seq = g.sent + 1;
            let Ok((target, bytes)) = g
                .transfer
                .frame(seq, base, &self.latest, self.region_budget)
            else {
                failed.push(*id);
                continue;
            };
            if self.server.send_stream(*id, STREAM, &bytes, false).is_err() {
                failed.push(*id);
                continue;
            }
            g.sent = seq;
            g.flight = Some((seq, target));
            g.deadline = Instant::now() + TIMEOUT;
        }
        for id in failed {
            self.server.kick(id, "Guest stalled");
            self.drop_guest(id);
        }
    }
    fn receive_datagram(&mut self, id: PeerId, data: &[u8]) -> Result<(), String> {
        let g = self.guests.get_mut(&id).ok_or("Unknown guest")?;
        let mut r = Reader(data);
        if !g.admitted || r.byte()? != 5 {
            return Err("Unexpected guest datagram".into());
        }
        take_input(g, read_input(&mut r, self.latest.epoch)?);
        Ok(())
    }
    fn receive(&mut self, id: PeerId, data: &[u8]) -> Result<(), String> {
        let taken: Vec<u8> = self.guests.values().filter_map(|g| g.seat).collect();
        let g = self.guests.get_mut(&id).ok_or("Unknown guest")?;
        for frame in g.frames.feed(data)? {
            let mut r = Reader(&frame);
            match r.byte()? {
                1 if !g.admitted => {
                    if r.u32()? != SCHEMA || r.bytes(32)? != self.invite.build {
                        return Err("Incompatible game build".into());
                    }
                    let supplied = r.bytes(32)?;
                    let key = hmac::Key::new(hmac::HMAC_SHA256, &self.invite.token);
                    let tag = hmac::sign(&key, supplied);
                    hmac::verify(&key, &self.invite.token, tag.as_ref())
                        .map_err(|_| "Admission refused")?;
                    r.done()?;
                    if self.locked {
                        return Err("Joins paused".into());
                    }
                    let seat = (self.first_seat..=MAX_SEAT)
                        .find(|s| !taken.contains(s))
                        .ok_or("No free player seat")?;
                    g.admitted = true;
                    g.seat = Some(seat);
                    let mut assigned = vec![6, seat];
                    assigned.extend(self.latest.epoch.to_le_bytes());
                    self.server
                        .send_stream(id, STREAM, &framed(assigned)?, false)
                        .map_err(|e| e.to_string())?;
                    self.changes.push(SeatChange::Joined(seat));
                }
                3 if g.admitted => {
                    let seq = r.u64()?;
                    r.done()?;
                    let flight = g.flight.take().ok_or("Unexpected acknowledgement")?;
                    if seq != flight.0 {
                        return Err("Invalid acknowledgement".into());
                    }
                    g.acked = Some(flight);
                }
                4 if g.admitted => {
                    r.done()?;
                }
                5 if g.admitted => take_input(g, read_input(&mut r, self.latest.epoch)?),
                _ => return Err("Unexpected guest message".into()),
            }
            if g.flight.is_none() {
                g.deadline = Instant::now() + TIMEOUT;
            }
        }
        Ok(())
    }
}

/// Holds the ticks of an input frame a guest hasn't applied. Copies and
/// old ticks are normal on datagrams and change nothing.
fn take_input(g: &mut Guest, ticks: Vec<(u64, InputSample)>) {
    if g.applied == 0
        && g.pending.is_empty()
        && let Some((newest, _)) = ticks.first()
    {
        // Start at the newest tick: older history is from before the seat.
        g.applied = newest - 1;
    }
    for (tick, sample) in ticks {
        if tick > g.applied && tick <= g.applied + INPUT_WINDOW {
            g.pending.entry(tick).or_insert(sample);
        }
    }
}

#[derive(Default)]
struct Effects {
    queued: std::collections::VecDeque<(u64, u64, Vec<u8>)>,
    bytes: usize,
}

impl Effects {
    fn push(&mut self, frame: &[u8]) -> Result<(), String> {
        let mut r = Reader(frame);
        let epoch = r.u64()?;
        let tick = r.u64()?;
        if self.queued.len() >= 4096 || self.bytes + r.0.len() > 4 * MAX_FRAME {
            return Err("Too many unread effects: reconnect to the game".into());
        }
        self.bytes += r.0.len();
        self.queued.push_back((epoch, tick, r.0.to_vec()));
        Ok(())
    }

    fn take(&mut self, epoch: u64) -> Vec<(u64, Vec<u8>)> {
        let mut ready = Vec::new();
        while self
            .queued
            .front()
            .is_some_and(|(scene, _, _)| *scene <= epoch)
        {
            let (scene, tick, bytes) = self.queued.pop_front().unwrap();
            self.bytes -= bytes.len();
            if scene == epoch {
                ready.push((tick, bytes));
            }
        }
        ready
    }
}

/// A read-only replica. It applies each update atomically before acknowledging.
pub struct LanClient {
    client: Client,
    invite: Invite,
    frames: Framer,
    state: Snapshot,
    seq: u64,
    heartbeat: Instant,
    seat: Option<u8>,
    input_epoch: u64,
    /// The ticks of input sent last, oldest first.
    history: std::collections::VecDeque<(u64, InputSample)>,
    effects: Effects,
    poses: Vec<PoseBatch>,
    headsets: Vec<HeadsetBatch>,
}

impl Drop for LanClient {
    fn drop(&mut self) {
        if self.client.is_established() && !self.client.is_closed() {
            // Flush a normal departure now. A lost close still uses the idle timeout.
            self.client.close("Guest left");
            self.client.poll();
        }
    }
}

impl LanClient {
    pub fn connect(
        invite: Invite,
        trusted_build: [u8; 32],
        opts: ClientOptions,
    ) -> Result<Self, String> {
        if invite.build != trusted_build {
            return Err("Invite does not match the installed game build".into());
        }
        let client = match &invite.relay {
            Some(room) => Client::relayed(invite.address, invite.fingerprint, room, opts),
            None => Client::connect(invite.address, invite.fingerprint, opts),
        }
        .map_err(|e| e.to_string())?;
        Ok(Self {
            client,
            invite,
            frames: Framer::default(),
            state: Snapshot::default(),
            seq: 0,
            heartbeat: Instant::now(),
            seat: None,
            input_epoch: 0,
            history: std::collections::VecDeque::new(),
            effects: Effects::default(),
            poses: Vec::new(),
            headsets: Vec::new(),
        })
    }
    /// Only effects for the active scene. Its baseline can arrive later.
    pub fn take_effects(&mut self) -> Vec<(u64, Vec<u8>)> {
        if self.seq == 0 {
            return Vec::new();
        }
        self.effects.take(self.state.epoch)
    }
    /// Tell the host this seat is free even if the app is about to suspend.
    pub fn leave(&mut self) {
        self.client.close("Left the game");
        self.client.poll();
    }

    /// The player seat the host gave this guest, once admitted.
    pub fn seat(&self) -> Option<u8> {
        self.seat
    }
    /// Sends this guest's input for its fixed tick `tick`, with the ticks
    /// before it, as a datagram (the stream when too large). Ticks rise by
    /// one; a jump starts the history over.
    pub fn send_input(&mut self, tick: u64, sample: InputSample) -> Result<(), String> {
        if self.seat.is_none() || !self.client.is_established() {
            return Ok(());
        }
        if tick == 0 || tick > u64::MAX - INPUT_WINDOW {
            return Err("Invalid input tick: start counting at 1".into());
        }
        write_sample(&mut Vec::new(), &sample)?;
        if self
            .history
            .back()
            .is_some_and(|(last, _)| *last + 1 != tick)
        {
            self.history.clear();
        }
        self.history.push_back((tick, sample));
        while self.history.len() > INPUT_HISTORY {
            self.history.pop_front();
        }
        let body = input_body(self.input_epoch, tick, self.history.make_contiguous())?;
        match self.client.send_datagram(&body) {
            Ok(_) => Ok(()),
            Err(crate::NetError::DatagramTooLarge { .. }) => self
                .client
                .send_stream(STREAM, &framed(body)?, false)
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn state(&self) -> Option<&Snapshot> {
        (self.seq != 0).then_some(&self.state)
    }
    pub fn sequence(&self) -> u64 {
        self.seq
    }
    /// Replaceable motion from the last poll. Does not advance the snapshot base.
    pub fn poses(&self) -> &[PoseBatch] {
        &self.poses
    }
    /// The players' headsets from the last poll.
    pub fn headsets(&self) -> &[HeadsetBatch] {
        &self.headsets
    }
    pub fn poll(&mut self) -> Result<bool, String> {
        self.poses.clear();
        self.headsets.clear();
        let mut changed = false;
        for event in self.client.poll() {
            match event {
                Event::Established => {
                    let mut b = vec![1];
                    b.extend(SCHEMA.to_le_bytes());
                    b.extend(self.invite.build);
                    b.extend(self.invite.token);
                    self.client
                        .send_stream(STREAM, &framed(b)?, false)
                        .map_err(|e| e.to_string())?;
                }
                Event::Stream {
                    stream: STREAM,
                    data,
                    fin: false,
                } => {
                    for body in self.frames.feed(&data)? {
                        if body.first() == Some(&6) {
                            if body.len() != 10 || self.seat.is_some() || body[1] > MAX_SEAT {
                                return Err("Invalid seat".into());
                            }
                            self.seat = Some(body[1]);
                            self.input_epoch = u64::from_le_bytes(body[2..].try_into().unwrap());
                            continue;
                        }
                        if body.first() == Some(&7) {
                            if self.seat.is_none() {
                                return Err("Invalid effects frame".into());
                            }
                            self.effects.push(&body[1..])?;
                            continue;
                        }
                        let (seq, state) = apply_state(&body, self.seq, &self.state)?;
                        self.seq = seq;
                        if state.epoch != self.input_epoch {
                            self.history.clear();
                            self.input_epoch = state.epoch;
                        }
                        self.state = state;
                        changed = true;
                        let mut b = vec![3];
                        b.extend(seq.to_le_bytes());
                        self.client
                            .send_stream(STREAM, &framed(b)?, false)
                            .map_err(|e| e.to_string())?;
                    }
                }
                Event::Datagram(data) if data.first() == Some(&9) => {
                    self.headsets.push(read_headsets(&data)?);
                }
                Event::Datagram(data) => self.poses.push(read_poses(&data)?),
                Event::Closed { reason } => return Err(reason),
                _ => return Err("Unexpected host traffic".into()),
            }
        }
        if self.client.is_established() && self.heartbeat.elapsed() > Duration::from_secs(2) {
            self.client
                .send_stream(STREAM, &framed(vec![4])?, false)
                .map_err(|e| e.to_string())?;
            self.heartbeat = Instant::now();
        }
        if let Some(error) = self.client.relay_error() {
            return Err(error.into());
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Snapshot {
        let a = ActorState {
            id: "player".into(),
            template: "player".into(),
            pose: [0.; 16],
            reset_tick: 0,
            visible: true,
            appearance: b"{}".to_vec(),
        };
        Snapshot {
            epoch: 1,
            tick: 1,
            scene: "First".into(),
            actors: BTreeMap::from([(a.id.clone(), a)]),
            ..Default::default()
        }
    }
    #[test]
    fn motion_and_stops_go_immediately_and_idle_actors_refresh() {
        let mut state = sample();
        let mut stops = BTreeMap::new();
        assert!(pose_datagrams(&state, &state, &mut stops).is_empty());
        let mut moving = state.clone();
        moving.actors.get_mut("player").unwrap().pose[10] = 4.;
        assert_eq!(pose_datagrams(&moving, &moving, &mut stops).len(), 1);
        assert_eq!(pose_datagrams(&state, &moving, &mut stops).len(), 1);
        for tick in 2..=3 {
            state.tick = tick;
            let packets = pose_datagrams(&state, &state, &mut stops);
            assert_eq!(packets.len(), 1);
            assert_eq!(read_poses(&packets[0]).unwrap().actors[0].pose[10], 0.);
        }
        state.tick = 4;
        assert!(pose_datagrams(&state, &state, &mut stops).is_empty());
        assert!(stops.is_empty());
        state.tick = 6;
        assert_eq!(pose_datagrams(&state, &state, &mut stops).len(), 1);
    }

    #[test]
    fn a_frame_carries_its_newest_headset_and_the_actions_before_it() {
        let tick = |n: u8| InputSample {
            headset: vec![n; 120],
            ..Default::default()
        };
        let history: Vec<_> = (1..=8).map(|n| (u64::from(n), tick(n))).collect();
        let body = input_body(3, 8, &history).unwrap();
        assert!(body.len() < 200, "{}", body.len());
        assert!(read_input(&mut Reader(&body[1..]), 4).unwrap().is_empty());
        let got = read_input(&mut Reader(&body[1..]), 3).unwrap();
        assert_eq!(got.len(), 8);
        assert_eq!(got[0], (8, tick(8)));
        assert!(got[1..].iter().all(|(_, s)| s.headset.is_empty()));
        let big = [(
            1,
            InputSample {
                headset: vec![0; MAX_HEADSET + 1],
                ..tick(0)
            },
        )];
        assert!(input_body(3, 1, &big).is_err());
    }

    #[test]
    fn every_headset_fits_datagrams_and_bad_ones_are_refused() {
        let mut state = sample();
        for seat in 0..=MAX_SEAT {
            state.headsets.insert(seat, vec![seat + 1; 120]);
        }
        let packets = headset_datagrams(&state).unwrap();
        assert!(packets.len() > 1 && packets.iter().all(|p| p.len() <= POSE_BYTES));
        let got: BTreeMap<_, _> = packets
            .iter()
            .flat_map(|p| read_headsets(p).unwrap().seats)
            .collect();
        assert_eq!(got, state.headsets);
        assert!(read_headsets(&packets[0][..packets[0].len() - 1]).is_err());
        state.headsets.insert(1, Vec::new());
        assert!(headset_datagrams(&state).is_err());
    }

    #[test]
    fn what_players_hold_goes_out_once_until_it_changes() {
        let mut a = sample();
        a.held = b"[1]".to_vec();
        let bytes = state_frame(1, None, &a).unwrap();
        let (_, got) = apply_state(&bytes[4..], 0, &Snapshot::default()).unwrap();
        assert_eq!(got, a);
        let mut b = a.clone();
        b.tick = 2;
        let same = state_frame(2, Some((1, &a)), &b).unwrap();
        assert_eq!(apply_state(&same[4..], 1, &got).unwrap().1, b);
        b.held.clear();
        let gone = state_frame(2, Some((1, &a)), &b).unwrap();
        assert_eq!(apply_state(&gone[4..], 1, &got).unwrap().1, b);
    }

    #[test]
    fn a_reset_survives_a_lost_datagram_and_an_unchanged_pose() {
        let old = sample();
        let mut next = old.clone();
        next.tick = 2;
        next.actors.get_mut("player").unwrap().reset_tick = 2;
        let packets = pose_datagrams(&next, &old, &mut BTreeMap::new());
        assert_eq!(read_poses(&packets[0]).unwrap().actors[0].reset_tick, 2);
        next.tick = 5;
        let delta = state_frame(2, Some((1, &old)), &next).unwrap();
        assert_eq!(apply_state(&delta[4..], 1, &old).unwrap().1, next);
    }

    #[test]
    fn pose_packets_split_at_actor_boundaries_and_reject_bad_samples() {
        let mut state = sample();
        let mut a = state.actors.remove("player").unwrap();
        for i in 0..40 {
            a.id = format!("{i:0256}");
            a.pose[10] = i as f32;
            state.actors.insert(a.id.clone(), a.clone());
        }
        let packets = pose_datagrams(&state, &Snapshot::default(), &mut BTreeMap::new());
        assert!(packets.len() > 1);
        let mut got = BTreeMap::new();
        for packet in &packets {
            assert!(packet.len() <= POSE_BYTES);
            let batch = read_poses(packet).unwrap();
            assert_eq!((batch.epoch, batch.tick), (state.epoch, state.tick));
            got.extend(batch.actors.into_iter().map(|a| (a.id, a.pose)));
        }
        assert_eq!(got.len(), state.actors.len());
        for (id, pose) in got {
            assert_eq!(pose, state.actors[&id].pose);
        }
        let mut bad = packets[0].clone();
        bad.pop();
        assert!(read_poses(&bad).is_err());
        bad.truncate(bad.len() - 3);
        bad.extend(f32::NAN.to_le_bytes());
        assert!(read_poses(&bad).is_err());
    }

    #[test]
    fn fragmented_frames_and_acknowledged_deltas_apply_atomically() {
        let a = sample();
        let bytes = state_frame(1, None, &a).unwrap();
        let mut f = Framer::default();
        let mut frames = vec![];
        for chunk in bytes.chunks(3) {
            frames.extend(f.feed(chunk).unwrap());
        }
        let (_, baseline) = apply_state(&frames[0], 0, &Snapshot::default()).unwrap();
        assert_eq!(baseline, a);
        let mut b = a.clone();
        b.tick = 2;
        b.actors.clear();
        let bytes = state_frame(2, Some((1, &a)), &b).unwrap();
        let (_, next) = apply_state(&bytes[4..], 1, &baseline).unwrap();
        assert_eq!(next, b);
        assert!(apply_state(&bytes[4..], 0, &baseline).is_err());
        assert_eq!(baseline, a);
    }
    #[test]
    fn seat_states_ride_every_frame_and_bad_ones_are_refused() {
        let mut a = sample();
        a.seats.insert(
            1,
            SeatState {
                input_tick: 41,
                actor: "player".into(),
                motor: vec![7; 12],
            },
        );
        let bytes = state_frame(1, None, &a).unwrap();
        let (_, got) = apply_state(&bytes[4..], 0, &Snapshot::default()).unwrap();
        assert_eq!(got, a);
        // A delta with no actor change still carries the seat's new tick.
        let mut b = a.clone();
        b.tick = 2;
        b.seats.get_mut(&1).unwrap().input_tick = 42;
        let delta = state_frame(2, Some((1, &a)), &b).unwrap();
        let (_, next) = apply_state(&delta[4..], 1, &got).unwrap();
        assert_eq!(next.seats[&1].input_tick, 42);
        let mut bad = a.clone();
        bad.seats.insert(MAX_SEAT + 1, SeatState::default());
        assert!(state_frame(1, None, &bad).is_err());
        let mut big = a.clone();
        big.seats.get_mut(&1).unwrap().motor = vec![0; MAX_SEAT_MOTOR + 1];
        assert!(state_frame(1, None, &big).is_err());
    }
    #[test]
    fn input_history_round_trips_in_runs_and_refuses_bad_ones() {
        let held = |h: bool| InputSample {
            actions: BTreeMap::from([(
                "Jump".to_string(),
                ActionInput {
                    held: h,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let history: Vec<_> = (1..=10).map(|t| (t, held(t >= 8))).collect();
        let body = input_body(41, 10, &history).unwrap();
        // Two runs: three held ticks, then five released.
        assert_eq!(body[17], 2);
        assert!(read_input(&mut Reader(&body[1..]), 42).unwrap().is_empty());
        assert!(read_input(&mut Reader(&body[1..]), 40).is_err());
        let got = read_input(&mut Reader(&body[1..]), 41).unwrap();
        let want: Vec<_> = (3..=10).rev().map(|t| (t, held(t >= 8))).collect();
        assert_eq!(got, want);
        // History reaching before tick 1 is refused.
        for tick in [2, u64::MAX] {
            let body = input_body(41, tick, &history[..8]).unwrap();
            assert!(read_input(&mut Reader(&body[1..]), 41).is_err());
        }
    }
    #[test]
    fn scene_effects_wait_for_the_baseline_and_drop_old_scenes() {
        let mut queue = Effects::default();
        let push = |q: &mut Effects, epoch: u64, tick: u64| {
            let mut data = epoch.to_le_bytes().to_vec();
            data.extend(tick.to_le_bytes());
            data.push(10);
            q.push(&data).unwrap();
        };
        push(&mut queue, 1, 10);
        push(&mut queue, 2, 11);
        push(&mut queue, 2, 12);
        assert_eq!(queue.take(1), [(10, vec![10])]);
        assert!(queue.take(1).is_empty());
        assert_eq!(queue.take(2), [(11, vec![10]), (12, vec![10])]);
        push(&mut queue, 2, 13);
        push(&mut queue, 3, 14);
        assert_eq!(queue.take(3), [(14, vec![10])]);
        assert_eq!(queue.bytes, 0);
        assert!(queue.push(&[0; 15]).is_err());
        for _ in 0..4 {
            queue.push(&vec![0; MAX_FRAME]).unwrap();
        }
        assert!(queue.push(&[0; 100]).is_err());
    }

    #[test]
    fn a_full_snapshot_can_share_a_receive_with_the_next_frame() {
        let mut stream = Framer::default();
        let first = framed(vec![3; MAX_FRAME]).unwrap();
        assert!(stream.feed(&first[..2]).unwrap().is_empty());
        assert!(stream.feed(&first[2..first.len() - 1]).unwrap().is_empty());
        let mut last = vec![3];
        last.extend(framed(vec![2]).unwrap());
        assert_eq!(stream.feed(&last).unwrap(), [vec![3; MAX_FRAME], vec![2]]);
    }

    #[test]
    fn malformed_and_oversized_state_is_refused() {
        assert!(
            Framer::default()
                .feed(&((MAX_FRAME + 1) as u32).to_le_bytes())
                .is_err()
        );
        let mut s = sample();
        s.actors.get_mut("player").unwrap().pose[0] = f32::NAN;
        assert!(state_frame(1, None, &s).is_err());
        let s = sample();
        let bytes = state_frame(1, None, &s).unwrap();
        assert!(apply_state(&bytes[4..bytes.len() - 1], 0, &Snapshot::default()).is_err());
        let mut extra = bytes[4..].to_vec();
        extra.push(0);
        assert!(apply_state(&extra, 0, &Snapshot::default()).is_err());
    }
    #[test]
    fn region_deltas_carry_changes_and_removals_and_refuse_bad_ones() {
        let mut a = sample();
        let region = |n: u8| Region {
            revision: u64::from(n),
            data: vec![n; 4].into(),
        };
        a.regions.insert("p/one".into(), region(1));
        a.regions.insert("p/two".into(), region(2));
        let bytes = state_frame(1, None, &a).unwrap();
        let (_, got) = apply_state(&bytes[4..], 0, &Snapshot::default()).unwrap();
        assert_eq!(got, a);
        let mut b = a.clone();
        b.regions.remove("p/one");
        b.regions.insert("p/two".into(), region(3));
        let delta = state_frame(2, Some((1, &a)), &b).unwrap();
        assert!(delta.len() < bytes.len());
        assert_eq!(apply_state(&delta[4..], 1, &got).unwrap().1, b);
        // A removal of something the guest never had is refused.
        let delta = state_frame(2, Some((1, &a)), &b).unwrap();
        assert!(apply_state(&delta[4..], 1, &sample()).is_err());
    }
    #[test]
    fn removing_a_large_roster_of_regions_restarts_from_a_baseline() {
        let mut old = sample();
        let latest = Arc::new(sample());
        for i in 0..5000 {
            old.regions.insert(
                format!("section/{i:0240}"),
                Region {
                    revision: 1,
                    data: vec![1].into(),
                },
            );
        }
        check(&old).unwrap();
        assert!(state_frame(2, Some((1, &old)), &latest).is_err());
        let (sent, bytes) = Transfer::default()
            .frame(2, Some((1, &old)), &latest, check(&latest).unwrap())
            .unwrap();
        assert_eq!(apply_state(&bytes[4..], 1, &old).unwrap().1, *latest);
        assert!(Arc::ptr_eq(&sent, &latest));
    }

    #[test]
    fn region_budget_also_bounds_data_accumulated_across_frames() {
        let mut old = sample();
        let data: Arc<[u8]> = vec![9; 256 * 1024].into();
        for i in 0..MAX_REGION_BYTES / data.len() {
            old.regions.insert(
                format!("p/{i}"),
                Region {
                    revision: 1,
                    data: data.clone(),
                },
            );
        }
        check(&old).unwrap();
        let mut more = old.clone();
        more.regions
            .insert("p/next".into(), Region { revision: 1, data });
        assert!(check(&more).is_err());
        let oversized = encode_state(2, Some((1, &old)), &more, &more.regions).unwrap();
        assert!(apply_state(&oversized[4..], 1, &old).is_err());
    }

    #[test]
    fn staging_splits_regions_by_budget_and_finishes_with_the_latest() {
        let mut latest = sample();
        for i in 0..5u8 {
            latest.regions.insert(
                format!("p/{i}"),
                Region {
                    revision: 1,
                    data: vec![i; 100].into(),
                },
            );
        }
        let latest = Arc::new(latest);
        let first = stage(None, &latest, 250);
        assert_eq!(first.regions.len(), 2);
        let second = stage(Some(&first), &latest, 250);
        assert_eq!(second.regions.len(), 4);
        let third = stage(Some(&second), &latest, 250);
        assert!(Arc::ptr_eq(&third, &latest));
    }

    #[test]
    fn a_changing_prefix_cannot_starve_a_large_join_or_outlive_an_epoch() {
        let mut live = Arc::new(sample());
        for i in 0..4u8 {
            Arc::make_mut(&mut live).regions.insert(
                format!("p/{i}"),
                Region {
                    revision: 1,
                    data: vec![i; 100].into(),
                },
            );
        }
        let first = live.clone();
        let mut transfer = Transfer::default();
        let mut guest = Snapshot::default();
        for seq in 1..=5 {
            let base = (seq > 1).then_some((seq - 1, &guest));
            let (target, bytes) = transfer.frame(seq, base, &live, 125).unwrap();
            guest = apply_state(&bytes[4..], seq - 1, &guest).unwrap().1;
            assert_eq!(guest, *target);
            if seq <= 4 {
                assert_eq!(guest.regions.len(), seq as usize);
                if seq == 4 {
                    assert_eq!(guest, *first);
                }
            } else {
                assert_eq!(guest, *live);
            }
            let state = Arc::make_mut(&mut live);
            state.tick += 1;
            state.regions.get_mut("p/0").unwrap().revision += 1;
        }
        transfer.frame(6, None, &live, 125).unwrap();
        let next = Arc::new(Snapshot {
            epoch: live.epoch + 1,
            ..sample()
        });
        let (target, _) = transfer.frame(7, None, &next, 125).unwrap();
        assert!(Arc::ptr_eq(&target, &next));
    }

    #[test]
    fn bulk_removal_restarts_from_a_bounded_baseline() {
        let mut large = sample();
        for n in 0..5000 {
            large.regions.insert(
                format!("plugin/{n:0240}"),
                Region {
                    revision: 1,
                    data: Vec::new().into(),
                },
            );
        }
        let latest = Arc::new(sample());
        let base = Some((1, &large));
        assert!(state_frame(2, base, &latest).is_err());
        let (_, bytes) = Transfer::default()
            .frame(2, base, &latest, check(&latest).unwrap())
            .unwrap();
        assert_eq!(apply_state(&bytes[4..], 1, &large).unwrap().1, *latest);
    }
    #[test]
    fn new_epoch_requires_a_full_baseline() {
        let a = sample();
        let mut b = a.clone();
        b.epoch = 2;
        b.tick = 0;
        b.scene = "Next".into();
        let delta = state_frame(2, Some((1, &a)), &b).unwrap();
        assert!(apply_state(&delta[4..], 1, &a).is_err());
        let full = state_frame(2, None, &b).unwrap();
        assert_eq!(apply_state(&full[4..], 1, &a).unwrap().1, b);
    }
}
