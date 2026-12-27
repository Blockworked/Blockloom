//! A headset's poses on the wire: a guest's own each tick with its input,
//! and every player's back from the host. A whole frame of them is under 140
//! bytes, so it rides in a datagram and a lost one costs a tick.

use crate::vr_player::{Seen, VrStand};
use blockloom_core::sense::{VrPoseSense, VrSense};

/// How far from the middle of the world a pose may claim to be, metres.
const FAR: f32 = 1.0e6;

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn float(&mut self, v: f32) {
        self.0.extend(v.to_le_bytes());
    }
    fn floats(&mut self, all: &[f32]) {
        all.iter().for_each(|v| self.float(*v));
    }
    /// Numbers from -1 to 1, to a thirtieth of a thousandth.
    fn units(&mut self, all: &[f32]) {
        for v in all {
            let v = (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
            self.0.extend(v.to_le_bytes());
        }
    }
    fn whole(&mut self, v: u32) {
        self.0.extend(v.to_le_bytes());
    }
}

/// Reads what [`Out`] wrote. Anything short, unfinished or not a number
/// answers `None`: another machine sent it.
struct In<'a>(&'a [u8]);

impl In<'_> {
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }
    fn byte(&mut self) -> Option<u8> {
        self.bytes::<1>().map(|b| b[0])
    }
    fn whole(&mut self) -> Option<u32> {
        self.bytes().map(u32::from_le_bytes)
    }
    fn float(&mut self) -> Option<f32> {
        let v = f32::from_le_bytes(self.bytes()?);
        (v.is_finite() && v.abs() <= FAR).then_some(v)
    }
    fn floats<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = self.float()?;
        }
        Some(out)
    }
    fn units<const N: usize>(&mut self) -> Option<[f32; N]> {
        let mut out = [0.0; N];
        for v in &mut out {
            *v = f32::from(i16::from_le_bytes(self.bytes()?)) / f32::from(i16::MAX);
        }
        Some(out)
    }
    /// A direction or a turn, one long.
    fn unit<const N: usize>(&mut self) -> Option<[f32; N]> {
        let v = self.units::<N>()?;
        let length = v.iter().map(|v| v * v).sum::<f32>().sqrt();
        (length > 0.5).then(|| v.map(|v| v / length))
    }
}

/// What a guest's headset says this tick. Off is one byte.
pub fn encode(vr: &VrSense) -> Vec<u8> {
    let mut out = Out::default();
    if !vr.on {
        return vec![0];
    }
    out.0.push(
        1 | u8::from(vr.left.tracked) << 1
            | u8::from(vr.right.tracked) << 2
            | u8::from(vr.origin.is_some()) << 3
            | u8::from(vr.head.tracked) << 4
            | u8::from(vr.left.bare) << 5
            | u8::from(vr.right.bare) << 6
            | u8::from(vr.room) << 7,
    );
    for part in [&vr.head, &vr.left, &vr.right] {
        out.floats(&part.position);
        out.units(&part.rotation);
        out.units(&part.forward);
    }
    for hand in [&vr.left, &vr.right] {
        out.units(&[hand.grip, hand.trigger, hand.stick[0], hand.stick[1]]);
        // A finger needs no more than a byte.
        out.0
            .extend(hand.fingers.map(|f| (f.clamp(0.0, 1.0) * 255.0) as u8));
    }
    out.floats(&vr.walked);
    out.float(vr.height);
    out.whole(vr.jumps);
    out.floats(&vr.origin.unwrap_or_default());
    out.0
}

pub fn decode(bytes: &[u8]) -> Option<VrSense> {
    let mut r = In(bytes);
    let flags = r.byte()?;
    if flags & 1 == 0 {
        return r.0.is_empty().then(VrSense::default);
    }
    let mut parts = [VrPoseSense::default(); 3];
    for (part, bit) in parts.iter_mut().zip([4, 1, 2]) {
        part.position = r.floats()?;
        // A hand never seen yet has no turn or direction.
        let (turn, forward) = (r.units::<4>()?, r.units::<3>()?);
        part.tracked = flags >> bit & 1 == 1;
        let length = |v: &[f32]| v.iter().map(|v| v * v).sum::<f32>().sqrt();
        let (long, way) = (length(&turn), length(&forward));
        if long > 0.5 {
            part.rotation = turn.map(|v| v / long);
        }
        if way > 0.5 {
            part.forward = forward.map(|v| v / way);
        }
        part.tracked &= long > 0.5 && way > 0.5;
    }
    let [head, mut left, mut right] = parts;
    for hand in [&mut left, &mut right] {
        let [grip, trigger, x, y] = r.units()?;
        (hand.grip, hand.trigger, hand.stick) = (grip.max(0.0), trigger.max(0.0), [x, y]);
        hand.fingers = r.bytes::<5>()?.map(|f| f32::from(f) / 255.0);
    }
    left.bare = flags >> 5 & 1 == 1;
    right.bare = flags >> 6 & 1 == 1;
    let vr = VrSense {
        on: true,
        room: flags >> 7 & 1 == 1,
        head,
        left,
        right,
        walked: r.floats()?,
        height: r.float()?,
        jumps: r.whole()?,
        origin: r.floats().map(|at| (flags >> 3 & 1 == 1).then_some(at))?,
    };
    r.0.is_empty().then_some(vr)
}

/// One headset player as the host has them now: where they stand, for their
/// own headset, and where their head and hands are, for everybody's eyes.
pub fn encode_player(stand: Option<&VrStand>, seen: &Seen) -> Vec<u8> {
    let mut out = Out::default();
    let tracked = |i: usize| u8::from(seen.parts[i].is_some()) << i;
    out.0
        .push(tracked(0) | tracked(1) | tracked(2) | u8::from(stand.is_some()) << 3);
    for part in seen.parts.iter().flatten() {
        out.floats(&part[..3]);
        out.units(&part[3..]);
    }
    if let Some(stand) = stand {
        out.whole(stand.epoch);
        out.whole(stand.jumps);
        out.float(stand.yaw);
        out.floats(&stand.origin);
        out.floats(&stand.body);
    }
    out.0
}

/// What [`encode_player`] sent of the player in `seat` for host tick `tick`.
pub fn decode_player(seat: u8, tick: u64, bytes: &[u8]) -> Option<(Option<VrStand>, Seen)> {
    let mut r = In(bytes);
    let flags = r.byte()?;
    let mut seen = Seen {
        seat,
        ..Default::default()
    };
    for (i, part) in seen.parts.iter_mut().enumerate() {
        if flags >> i & 1 == 1 {
            let [x, y, z] = r.floats()?;
            let [a, b, c, d] = r.unit()?;
            *part = Some([x, y, z, a, b, c, d]);
        }
    }
    let stand = if flags >> 3 & 1 == 1 {
        Some(VrStand {
            on: true,
            tick,
            epoch: r.whole()?,
            jumps: r.whole()?,
            yaw: r.float()?,
            origin: r.floats()?,
            body: r.floats()?,
        })
    } else {
        None
    };
    r.0.is_empty().then_some((stand, seen))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: &[f32], b: &[f32]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
    }

    #[test]
    fn a_headsets_poses_cross_in_a_small_packet() {
        let turn = bevy::math::Quat::from_rotation_y(0.7).to_array();
        let hand = VrPoseSense {
            tracked: true,
            position: [1.25, 1.1, -200.5],
            forward: [0.0, 0.6, -0.8],
            rotation: turn,
            grip: 0.9,
            trigger: 0.2,
            stick: [-1.0, 0.25],
            fingers: [0.0, 0.2, 0.4, 0.8, 1.0],
            bare: true,
            ..Default::default()
        };
        let sent = VrSense {
            on: true,
            head: VrPoseSense {
                grip: 0.0,
                trigger: 0.0,
                stick: [0.0; 2],
                fingers: [0.0; 5],
                bare: false,
                ..hand
            },
            right: hand,
            room: true,
            walked: [0.5, -3.0],
            height: 1.7,
            jumps: 9,
            origin: Some([4.0, 0.0, 2.0]),
            ..Default::default()
        };
        let bytes = encode(&sent);
        assert!(bytes.len() <= 140, "{}", bytes.len());
        let got = decode(&bytes).unwrap();
        assert!(got.on && got.head.tracked && got.right.tracked && !got.left.tracked);
        assert!(near(&got.right.position, &hand.position));
        assert!(near(&got.right.rotation, &hand.rotation));
        assert!(near(&got.right.forward, &hand.forward));
        assert!(near(&got.right.stick, &hand.stick));
        let bent = |hand: &VrPoseSense| hand.fingers.map(|f| (f * 10.0).round());
        assert_eq!(bent(&got.right), bent(&hand));
        assert!(got.right.bare && !got.left.bare && got.room);
        assert!(near(&[got.right.grip, got.right.trigger], &[0.9, 0.2]));
        assert_eq!((got.jumps, got.origin), (9, sent.origin));
        assert!(near(&got.walked, &sent.walked) && got.height == 1.7);
        assert!(!decode(&encode(&VrSense::default())).unwrap().on);
    }

    #[test]
    fn a_bad_packet_is_nobody() {
        let good = encode(&VrSense {
            on: true,
            ..Default::default()
        });
        assert!(decode(&good).is_some());
        for bad in [&good[..good.len() - 1], &[], &[1, 2, 3]] {
            assert!(decode(bad).is_none());
        }
        let mut infinite = good.clone();
        infinite[1..5].copy_from_slice(&f32::INFINITY.to_le_bytes());
        assert!(decode(&infinite).is_none());
        let mut longer = good;
        longer.push(0);
        assert!(decode(&longer).is_none());
    }

    #[test]
    fn a_player_comes_back_with_where_they_stand() {
        let seen = Seen {
            seat: 3,
            parts: [Some([1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0]), None, None],
        };
        let stand = VrStand {
            on: true,
            tick: 77,
            epoch: 2,
            jumps: 5,
            yaw: 0.5,
            origin: [1.0, 0.0, 2.0],
            body: [1.0, 0.9, 2.0],
        };
        let bytes = encode_player(Some(&stand), &seen);
        assert!(bytes.len() <= 128);
        assert_eq!(decode_player(3, 77, &bytes), Some((Some(stand), seen)));
        let bytes = encode_player(None, &seen);
        assert_eq!(decode_player(3, 78, &bytes), Some((None, seen)));
        assert_eq!(decode_player(3, 78, &bytes[1..]), None);
    }
}
