//! Study 136. Isolated forwarder model with numbered pulses and no media or sockets.

use std::collections::BTreeSet;

#[derive(Debug, Copy, Clone, Eq, PartialEq)]
struct Session {
    room: u64,
    connection: u8,
    seat: usize,
    generation: u32,
}

#[derive(Clone, Copy)]
struct Member {
    session: Session,
    account: u8,
    team: Option<u8>,
    x: i16,
    consent: bool,
    push_to_talk: bool,
    expires_ms: u64,
}

struct Room {
    revision: u64,
    occupants: [Option<Member>; 4],
    door_open: bool,
    muted: BTreeSet<(u8, u8)>,
    blocked: BTreeSet<(u8, u8)>,
    last: [Option<(Session, u64, u64)>; 4],
}

#[derive(Clone, Copy)]
struct Pulse {
    sender: Session,
    revision: u64,
    sequence: u64,
}

struct Pending {
    pulse: Pulse,
    receiver: Session,
    queued_ms: u64,
}

impl Room {
    fn fixture() -> Self {
        Self {
            revision: 1,
            occupants: std::array::from_fn(|seat| {
                Some(Member {
                    session: Session {
                        room: 900,
                        connection: 10 + seat as u8,
                        seat,
                        generation: 1,
                    },
                    account: 20 + seat as u8,
                    team: [Some(1), Some(1), Some(2), None][seat],
                    x: [-2, 2, 1, 0][seat],
                    consent: true,
                    push_to_talk: true,
                    expires_ms: 5_000,
                })
            }),
            door_open: true,
            muted: BTreeSet::new(),
            blocked: BTreeSet::new(),
            last: [None; 4],
        }
    }

    // Only the trusted room can change membership, position or forwarding rules.
    fn update(&mut self, revision: u64, change: impl FnOnce(&mut Self)) {
        if revision > self.revision {
            change(self);
            self.revision = revision;
        }
    }

    fn member(&self, id: Session, now_ms: u64) -> Option<Member> {
        let member = self.occupants.get(id.seat).copied().flatten()?;
        (member.session == id
            && member.consent
            && member.team.is_some()
            && now_ms < member.expires_ms)
            .then_some(member)
    }

    fn can_send(&self, pulse: Pulse, now_ms: u64) -> Option<Member> {
        self.member(pulse.sender, now_ms)
            .filter(|sender| pulse.revision == self.revision && sender.push_to_talk)
    }

    fn eligible(&self, pulse: Pulse, receiver: Session, now_ms: u64) -> bool {
        let Some(from) = self.can_send(pulse, now_ms) else {
            return false;
        };
        let Some(to) = self.member(receiver, now_ms) else {
            return false;
        };
        let pair = (to.account, from.account);
        from.account != to.account
            && from.team == to.team
            && from.x.abs_diff(to.x) <= 8
            && (self.door_open || (from.x < 0) == (to.x < 0))
            && !self.muted.contains(&pair)
            && !self.blocked.contains(&pair)
            && !self.blocked.contains(&(pair.1, pair.0))
    }

    fn receive(&mut self, authenticated: u8, pulse: Pulse, now_ms: u64) -> Vec<Pending> {
        if authenticated != pulse.sender.connection || self.can_send(pulse, now_ms).is_none() {
            return vec![];
        }
        let last = &mut self.last[pulse.sender.seat];
        if let Some((owner, sequence, time)) = *last
            && owner == pulse.sender
            && (pulse.sequence <= sequence || now_ms.saturating_sub(time) < 20)
        {
            return vec![];
        }
        *last = Some((pulse.sender, pulse.sequence, now_ms));
        self.occupants
            .iter()
            .flatten()
            .filter(|member| self.eligible(pulse, member.session, now_ms))
            .map(|member| Pending {
                pulse,
                receiver: member.session,
                queued_ms: now_ms,
            })
            .collect()
    }

    // Recheck at egress. An approved envelope can outlive the permission to send it.
    fn egress(&self, pending: Vec<Pending>, now_ms: u64) -> Vec<(Session, u64)> {
        pending
            .into_iter()
            .filter(|p| {
                (p.queued_ms..=p.queued_ms.saturating_add(40)).contains(&now_ms)
                    && self.eligible(p.pulse, p.receiver, now_ms)
            })
            .map(|p| (p.receiver, p.pulse.sequence))
            .collect()
    }

    fn pulse(&self, seat: usize, sequence: u64) -> Pulse {
        Pulse {
            sender: self.occupants[seat].unwrap().session,
            revision: self.revision,
            sequence,
        }
    }
}

#[test]
fn authorized_egress_is_independent_of_local_spatialization() {
    let mut room = Room::fixture();
    let a = room.occupants[0].unwrap();
    let b = room.occupants[1].unwrap();
    for seat in 0..4 {
        let pulse = room.pulse(seat, seat as u64 + 1);
        let queue = room.receive(pulse.sender.connection, pulse, 0);
        let expected = match seat {
            0 => vec![(b.session, 1)],
            1 => vec![(a.session, 2)],
            _ => vec![],
        };
        assert_eq!(room.egress(queue, 0), expected);
    }
    let pan = |visible_x: Option<i16>, facing: i16, spatial: bool| {
        if !spatial {
            return 0;
        }
        visible_x.map_or(0, |x| (x - b.x).signum() * facing)
    };
    assert_eq!(pan(Some(a.x), 1, true), -1);
    assert_eq!(pan(Some(a.x), -1, true), 1);
    assert_eq!(pan(Some(a.x), -1, false), 0);
    assert_eq!(pan(None, 1, true), 0);
}

#[test]
fn acknowledged_changes_cut_queued_and_new_pulses() {
    let revoke: [fn(&mut Room); 10] = [
        |r| r.door_open = false,
        |r| r.occupants[1].as_mut().unwrap().x = 100,
        |r| r.occupants[0].as_mut().unwrap().team = Some(2),
        |r| r.occupants[1].as_mut().unwrap().team = None,
        |r| r.occupants[1].as_mut().unwrap().consent = false,
        |r| r.occupants[0].as_mut().unwrap().push_to_talk = false,
        |r| {
            r.muted.insert((21, 20));
        },
        |r| {
            r.blocked.insert((21, 20));
        },
        |r| {
            r.blocked.insert((20, 21));
        },
        |r| r.occupants[1] = None,
    ];
    for change in revoke {
        let mut room = Room::fixture();
        let listener = room.occupants[1].unwrap();
        let sent = room.pulse(0, 1);
        let queue = room.receive(10, sent, 0);
        assert_eq!(queue.len(), 1);
        room.update(3, change);
        room.update(2, |_| panic!("stale room update"));
        assert!(room.egress(queue, 1).is_empty());
        let stale = Pulse {
            sequence: 2,
            ..sent
        };
        assert!(room.receive(10, stale, 20).is_empty());
        let new = room.receive(10, room.pulse(0, 3), 40);
        assert!(
            !room
                .egress(new, 40)
                .iter()
                .any(|(to, _)| *to == listener.session)
        );
    }
}

#[test]
fn seat_reuse_cannot_transfer_an_old_grant_or_revive_queued_delivery() {
    let mut room = Room::fixture();
    let mut old = room.pulse(0, 1);
    let queued = room.receive(10, old, 0);
    let mut replacement = room.occupants[0].unwrap();
    replacement.session.generation += 1;
    replacement.account = 40;
    replacement.consent = false;
    room.update(2, |r| r.occupants[0] = Some(replacement));
    old.revision = room.revision;
    old.sequence = 3;
    assert!(room.egress(queued, 1).is_empty());
    assert!(room.receive(10, old, 20).is_empty());
    assert!(room.receive(10, room.pulse(0, 1), 20).is_empty());
    room.update(3, |r| r.occupants[0].as_mut().unwrap().consent = true);
    old.revision = room.revision;
    assert!(room.receive(10, old, 40).is_empty());
    let fresh = room.receive(10, room.pulse(0, 1), 40);
    assert_eq!(room.egress(fresh, 41).len(), 1);
}

#[test]
fn reject_wrong_connection_stale_sequences_expired_grants_and_late_packets() {
    let mut room = Room::fixture();
    let first = room.pulse(0, 1);
    let mut previous_room = first;
    previous_room.sender.room -= 1;
    assert!(room.receive(10, previous_room, 0).is_empty());
    assert!(room.receive(11, first, 0).is_empty());
    let queue = room.receive(10, first, 0);
    assert_eq!(queue.len(), 1);
    assert!(room.receive(10, room.pulse(0, 2), 19).is_empty());
    assert!(room.receive(10, first, 20).is_empty());
    assert!(room.egress(queue, 41).is_empty());
    let queue = room.receive(10, room.pulse(0, 2), 4_990);
    assert_eq!(queue.len(), 1);
    assert!(room.egress(queue, 5_000).is_empty());
    assert!(room.receive(10, room.pulse(0, 3), 5_010).is_empty());
}

#[test]
fn reconnect_drops_queued_deliveries_and_preserves_account_blocks() {
    let mut room = Room::fixture();
    let queue = room.receive(10, room.pulse(0, 1), 0);
    room.update(2, |room| {
        room.blocked.insert((21, 20));
        let listener = room.occupants[1].as_mut().unwrap();
        listener.session.generation += 1;
        listener.session.connection = 40;
    });
    assert!(room.egress(queue, 1).is_empty());
    let denied = room.receive(10, room.pulse(0, 2), 20);
    assert!(room.egress(denied, 20).is_empty());
    room.update(3, |room| {
        room.blocked.clear();
    });
    let accepted = room.receive(10, room.pulse(0, 3), 40);
    let new_listener = room.occupants[1].unwrap().session;
    assert_eq!(room.egress(accepted, 40), [(new_listener, 3)]);
}

#[test]
#[ignore = "requires Chromium and Playwright, see docs/audio-input.md"]
fn trusted_push_to_talk_and_local_opus_playback() {
    let mut room = Room::fixture();
    let speaker = room.occupants[0].unwrap().session;
    let spectator = room.occupants[3].unwrap().session;
    let allowed = [
        room.member(spectator, 0).is_some(),
        room.member(speaker, 5000).is_some(),
        room.member(speaker, 0).is_some(),
    ];
    assert_eq!(allowed, [false, false, true]);

    // Apply a door closure and mute between admission and egress, including their first packets.
    let mut routes = Vec::new();
    for seq in 1..=36 {
        let now = seq * 20;
        if seq == 17 {
            room.update(3, |r| r.door_open = true);
        } else if seq == 29 {
            room.update(5, |r| r.muted.clear());
        }
        let pending = room.receive(speaker.connection, room.pulse(0, seq), now);
        if seq == 9 {
            room.update(2, |r| r.door_open = false);
        } else if seq == 25 {
            room.update(4, |r| {
                r.muted.insert((21, 20));
            });
        }
        let seats: Vec<_> = room
            .egress(pending, now + 1)
            .into_iter()
            .map(|(to, _)| to.seat)
            .collect();
        routes.push(seats);
    }
    let status = std::process::Command::new("node")
        .arg("tests/voice_parent.cjs")
        .arg(format!("{allowed:?}"))
        .arg(format!("{routes:?}"))
        .status()
        .expect("Missing Node.js: install Node and the Loom browser test dependencies");
    assert!(status.success());
}
