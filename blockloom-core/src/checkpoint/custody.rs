//! One courier and one ticket per family. Only the family owns them, never a copied room.
//! The player checks the current installation and materialization before each live use.

use super::{BranchId, Point, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Commands carry intent only. A caller cannot declare the destination clear or the input live.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Transfer {
    Bind,
    Depart { from: Point, to: Point },
    Ready,
    Activate,
    Acknowledge,
    Cancel,
    Spend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Phase {
    Unbound,
    Controlled,
    Transit,
    Ready,
    Activated,
}

/// The family revision identifies this accepted occurrence independently of the room turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub revision: u64,
    pub point: Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Landing {
    revision: u64,
    cancelled: bool,
    acknowledged: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Trip {
    departure: Stamp,
    to: Point,
    ready: Option<u64>,
    landing: Option<Landing>,
}

impl Trip {
    fn endpoint(self, landing: Landing) -> Point {
        if landing.cancelled {
            self.departure.point
        } else {
            self.to
        }
    }

    fn revision(self) -> u64 {
        match self.landing {
            Some(end) => end.acknowledged.unwrap_or(end.revision),
            None => self.ready.unwrap_or(self.departure.revision),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Item {
    #[default]
    Absent,
    WithCourier,
    Spent(Stamp),
}

/// The bind revision identifies both roles. Only the last trip can be open.
/// Completed trips retain provenance, including cancellation and the first baseline ACK.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custody {
    issued: Option<Stamp>,
    ticket: Item,
    trips: Vec<Trip>,
    refresh: Option<u64>,
}

const BAD: &str = "Invalid courier custody: restore a verified family copy";
const STALE: &str = "Branch changed: check both current heads and try again";

impl Custody {
    pub fn phase(&self) -> Phase {
        match self.trips.last() {
            None if !self.bound() => Phase::Unbound,
            None => Phase::Controlled,
            Some(trip) => match trip.landing {
                Some(end) if end.acknowledged.is_some() => Phase::Controlled,
                Some(_) => Phase::Activated,
                None if trip.ready.is_some() => Phase::Ready,
                None => Phase::Transit,
            },
        }
    }

    pub fn bound(&self) -> bool {
        self.issued.is_some()
    }

    /// Persisted acknowledgment alone does not arm a new process's input.
    pub fn controlled(&self) -> bool {
        self.phase() == Phase::Controlled
    }

    pub fn issued_at(&self) -> Option<Stamp> {
        self.issued
    }

    pub fn spent_at(&self) -> Option<Stamp> {
        match self.ticket {
            Item::Spent(receipt) => Some(receipt),
            _ => None,
        }
    }

    pub fn spent(&self) -> bool {
        self.spent_at().is_some()
    }

    pub(super) fn spendable(&self) -> bool {
        self.controlled() && self.ticket == Item::WithCourier
    }

    /// No branch holds the courier in transit, even if the target is ready.
    pub fn holder(&self) -> Option<BranchId> {
        match self.trips.last() {
            Some(trip) => Some(trip.endpoint(trip.landing?).branch),
            None => Some(self.issued?.point.branch),
        }
    }

    pub fn destination(&self) -> Option<Point> {
        self.trips
            .last()
            .filter(|t| t.landing.is_none())
            .map(|t| t.to)
    }

    pub fn revision(&self) -> u64 {
        let trip = self.trips.last().map_or(0, |t| t.revision());
        trip.max(self.issued.map_or(0, |s| s.revision))
            .max(self.spent_at().map_or(0, |s| s.revision))
            .max(self.refresh.unwrap_or(0))
    }

    pub(super) fn resolves_at(&self, revision: u64) -> bool {
        self.refresh == Some(revision)
            || self
                .spent_at()
                .is_some_and(|spent| spent.revision == revision)
    }

    pub(super) fn revisions(&self) -> impl Iterator<Item = u64> + '_ {
        self.issued
            .map(|s| s.revision)
            .into_iter()
            .chain(self.spent_at().map(|s| s.revision))
            .chain(self.refresh)
            .chain(self.trips.iter().flat_map(|trip| {
                [
                    Some(trip.departure.revision),
                    trip.ready,
                    trip.landing.map(|l| l.revision),
                    trip.landing.and_then(|l| l.acknowledged),
                ]
                .into_iter()
                .flatten()
            }))
    }

    pub(super) fn validate(
        &self,
        selected: BranchId,
        live: impl Fn(BranchId) -> Option<Point>,
    ) -> Result<()> {
        let Some(issued) = self.issued else {
            return if self == &Self::default() {
                Ok(())
            } else {
                Err(BAD.into())
            };
        };
        let remaining = match self.phase() {
            Phase::Transit => 3,
            Phase::Ready => 2,
            Phase::Activated => 1,
            _ => 0,
        };
        if issued.revision == 0
            || self.ticket == Item::Absent
            || self.revision().checked_add(remaining).is_none()
        {
            return Err(BAD.into());
        }

        // Only a controlled branch may advance. All other observed heads remain pinned.
        let mut heads = BTreeMap::new();
        let mut held = Some(issued.point);
        let mut spent = self.spent_at();
        let mut last = issued.revision;
        for trip in &self.trips {
            let from = trip.departure.point;
            if from.branch == trip.to.branch
                || from.branch.number() == 0
                || trip.to.branch.number() == 0
            {
                return Err(BAD.into());
            }
            let start = held.take().ok_or(BAD)?;
            check_control(start, from, last, Some(trip.departure.revision), &mut spent)?;
            heads.insert(from.branch.number(), from);
            if let Some(known) = heads.insert(trip.to.branch.number(), trip.to)
                && known != trip.to
            {
                return Err(BAD.into());
            }
            last = trip.departure.revision;
            if let Some(ready) = trip.ready {
                if ready <= last {
                    return Err(BAD.into());
                }
                last = ready;
            }
            if let Some(end) = trip.landing {
                if end.revision <= last || (!end.cancelled && trip.ready.is_none()) {
                    return Err(BAD.into());
                }
                last = end.revision;
                if let Some(ack) = end.acknowledged {
                    if ack <= last {
                        return Err(BAD.into());
                    }
                    last = ack;
                    held = Some(trip.endpoint(end));
                }
            }
        }

        let owner = self
            .holder()
            .or_else(|| self.trips.last().map(|t| t.departure.point.branch));
        if owner != Some(selected) || selected.number() == 0 {
            return Err(BAD.into());
        }
        if let Some(start) = held {
            check_control(start, live(selected).ok_or(BAD)?, last, None, &mut spent)?;
            heads.remove(&selected.number());
        }
        if spent.is_some() || heads.values().any(|p| live(p.branch) != Some(*p)) {
            return Err(BAD.into());
        }
        if let Some(revision) = self.refresh
            && (!matches!(self.phase(), Phase::Ready | Phase::Controlled)
                || revision <= last.max(self.spent_at().map_or(0, |s| s.revision)))
        {
            return Err(BAD.into());
        }
        Ok(())
    }

    // Only the interval between a baseline ACK and the next departure can contain play.
    pub(super) fn check_events(
        &self,
        mut events: BTreeMap<u64, (Point, bool)>,
        now: Stamp,
        mut heads: BTreeMap<u64, Point>,
    ) -> Result<()> {
        let Some(mut lease) = self.issued else {
            return Ok(());
        };
        for trip in self.trips.iter().rev() {
            heads.insert(trip.to.branch.number(), trip.to);
        }
        heads.insert(lease.point.branch.number(), lease.point);
        for (_, (point, _)) in events.range(..lease.revision) {
            if heads
                .get(&point.branch.number())
                .is_some_and(|start| point.turn > start.turn)
            {
                return Err(BAD.into());
            }
        }
        if let Some(spend) = self.spent_at() {
            events.insert(spend.revision, (spend.point, false));
        }
        let mut after = events.range(lease.revision..).peekable();
        let check = |from: Stamp, to: Stamp, advances: bool, overhead: u64| -> Result<()> {
            let mut available = to.revision.checked_sub(from.revision).ok_or(BAD)?;
            if self
                .refresh
                .is_some_and(|r| from.revision < r && r <= to.revision)
            {
                available = available.checked_sub(1).ok_or(BAD)?;
            }
            let turns = to.point.turn.checked_sub(from.point.turn).ok_or(BAD)?;
            if from.point.branch != to.point.branch
                || (advances && turns == 0)
                || turns > available.checked_sub(overhead).ok_or(BAD)?
            {
                return Err(BAD.into());
            }
            Ok(())
        };
        for trip in self.trips.iter().map(Some).chain([None]) {
            let end = trip.map_or(now, |t| t.departure);
            while let Some((&revision, &(point, advances))) =
                after.next_if(|(r, _)| **r <= end.revision)
            {
                let next = Stamp { revision, point };
                check(lease, next, advances, u64::from(!advances))?;
                lease = next;
            }
            check(lease, end, false, u64::from(trip.is_some()))?;
            let Some(trip) = trip else { break };
            let Some(landing) = trip.landing else { break };
            let Some(revision) = landing.acknowledged else {
                break;
            };
            lease = Stamp {
                revision,
                point: trip.endpoint(landing),
            };
        }
        if after.next().is_some() {
            return Err(BAD.into());
        }
        Ok(())
    }

    pub(super) fn apply(
        &mut self,
        transfer: Transfer,
        selected: BranchId,
        live: impl Fn(BranchId) -> Option<Point>,
        revision: u64,
    ) -> Result<BranchId> {
        self.validate(selected, &live)?;
        let point = live(selected)
            .filter(|p| p.branch == selected && selected.number() != 0)
            .ok_or(STALE)?;
        if revision <= self.revision() {
            return Err("Stale courier request: refresh the current transfer".into());
        }
        // A departure must leave room for readiness, activation and acknowledgment.
        let reserve = match transfer {
            Transfer::Depart { .. } => 3,
            Transfer::Ready => 2,
            Transfer::Activate | Transfer::Cancel => 1,
            _ => 0,
        };
        revision
            .checked_add(reserve)
            .ok_or("Transfer revision limit: keep the current family")?;
        let mut next = selected;
        let mut refresh = None;
        match (self.phase(), transfer) {
            (Phase::Unbound, Transfer::Bind) => {
                self.issued = Some(Stamp { revision, point });
                self.ticket = Item::WithCourier;
            }
            (Phase::Controlled, Transfer::Depart { from, to }) => {
                if from != point
                    || from.branch == to.branch
                    || to.branch.number() == 0
                    || live(to.branch) != Some(to)
                {
                    return Err(STALE.into());
                }
                self.trips.push(Trip {
                    departure: Stamp { revision, point },
                    to,
                    ready: None,
                    landing: None,
                });
            }
            (Phase::Transit, Transfer::Ready) => {
                self.trips.last_mut().unwrap().ready = Some(revision);
            }
            (Phase::Ready, Transfer::Activate)
            | (Phase::Transit | Phase::Ready, Transfer::Cancel) => {
                let trip = self.trips.last_mut().unwrap();
                let landing = Landing {
                    revision,
                    cancelled: transfer == Transfer::Cancel,
                    acknowledged: None,
                };
                next = trip.endpoint(landing).branch;
                trip.landing = Some(landing);
            }
            (Phase::Activated, Transfer::Acknowledge) => {
                self.trips
                    .last_mut()
                    .unwrap()
                    .landing
                    .as_mut()
                    .unwrap()
                    .acknowledged = Some(revision);
            }
            (Phase::Controlled, Transfer::Acknowledge) | (Phase::Ready, Transfer::Ready) => {
                refresh = Some(revision);
            }
            (Phase::Controlled, Transfer::Spend) if self.spendable() => {
                self.ticket = Item::Spent(Stamp { revision, point });
            }
            (_, Transfer::Spend) => {
                return Err("Ticket unavailable: check control and the spend receipt".into());
            }
            _ => {
                return Err(
                    "Wrong transfer phase: check the current journey and choose its next step"
                        .into(),
                );
            }
        }
        self.refresh = refresh;
        Ok(next)
    }
}

// A spend must fall inside one acknowledged stay at its actual holder.
fn check_control(
    start: Point,
    end: Point,
    after: u64,
    before: Option<u64>,
    spent: &mut Option<Stamp>,
) -> Result<()> {
    // Each local turn also needs a separate family revision between custody events.
    let reachable = |a: Point, lo: u64, b: Point, hi: Option<u64>| {
        a.branch == b.branch
            && a.turn <= b.turn
            && hi.is_none_or(|rev| b.turn - a.turn < rev.saturating_sub(lo))
    };
    if let Some(stamp) = *spent
        && before.is_none_or(|n| stamp.revision < n)
    {
        if !reachable(start, after, stamp.point, Some(stamp.revision))
            || !reachable(stamp.point, stamp.revision, end, before)
        {
            return Err(BAD.into());
        }
        *spent = None;
    } else if !reachable(start, after, end, before) {
        return Err(BAD.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Transfer::*;
    use super::*;

    const A: Point = Point {
        branch: BranchId(1),
        turn: 3,
    };
    const B: Point = Point {
        branch: BranchId(2),
        turn: 8,
    };

    #[test]
    fn recovery_reserve_covers_widest_ids_spend_and_repeated_acknowledgements() {
        let widest = Point {
            branch: BranchId(u64::MAX),
            turn: u64::MAX,
        };
        let stamp = Stamp {
            revision: u64::MAX,
            point: widest,
        };
        let live = |branch| {
            if branch == A.branch {
                Some(A)
            } else {
                Some(widest)
            }
        };
        let mut c = Custody::default();
        c.apply(Bind, A.branch, live, 1).unwrap();
        let size = |c: &Custody| serde_json::to_vec(c).unwrap().len() as u64;
        // JSON hash elements can grow from 0 to 255, selected and revision from 1 to 20 digits.
        let envelope = |n, b| serde_json::to_vec(&(n, n, [b; 32])).unwrap().len() as u64;
        let metadata = envelope(u64::MAX, u8::MAX) - envelope(1, 0);
        assert_eq!(metadata, 102);
        let base = size(&c);
        let mut departed = c.clone();
        departed.trips.push(Trip {
            departure: stamp,
            to: widest,
            ready: None,
            landing: None,
        });
        let spent = {
            let mut with_spend = departed.clone();
            with_spend.ticket = Item::Spent(stamp);
            with_spend.refresh = Some(u64::MAX);
            size(&with_spend) - size(&departed)
        };
        // One comma when there is already a trip. Refresh is replaced on each restart.
        let preflight = metadata + size(&departed) + 1 - base + spent;
        assert_eq!(preflight, 425);
        assert!(preflight <= super::super::disk::TRIP);
        for cancelled in [false, true] {
            let mut arrived = departed.clone();
            let trip = &mut arrived.trips[0];
            trip.ready = Some(u64::MAX);
            trip.landing = Some(Landing {
                revision: u64::MAX,
                cancelled,
                acknowledged: Some(u64::MAX),
            });
            let growth = metadata + size(&arrived) - size(&departed) + spent;
            assert_eq!(growth, 315 - u64::from(cancelled));
            assert!(growth <= super::super::disk::TRIP);
            // A following departure clears refresh and needs no second metadata envelope.
            arrived.ticket = Item::Spent(stamp);
            arrived.trips.push(departed.trips[0]);
            let onward = metadata + size(&arrived) - size(&departed);
            assert_eq!(onward, 508 - u64::from(cancelled));
            assert!(onward <= super::super::disk::TRIP);
        }
    }

    fn live(id: BranchId) -> Option<Point> {
        [A, B].into_iter().find(|p| p.branch == id)
    }

    fn step(c: &mut Custody, selected: &mut BranchId, cmd: Transfer, expected: Phase) {
        let revision = c.revision() + 1;
        *selected = c.apply(cmd, *selected, live, revision).unwrap();
        assert_eq!(c.revision(), revision);
        assert_eq!(c.phase(), expected);
        assert_eq!(c.spendable(), expected == Phase::Controlled && !c.spent());
        let bytes = serde_json::to_vec(c).unwrap();
        *c = serde_json::from_slice(&bytes).unwrap();
        c.validate(*selected, live).unwrap();
    }

    fn refused(c: &mut Custody, selected: BranchId, cmd: Transfer) {
        let before = c.clone();
        assert!(
            c.apply(cmd, selected, live, c.revision().saturating_add(1))
                .is_err()
        );
        assert_eq!(*c, before);
    }

    #[test]
    fn readiness_refresh_and_cancellation_cross_twenty_digit_revisions() {
        let mut c = Custody::default();
        let mut selected = A.branch;
        c.apply(Bind, selected, live, 10u64.pow(19) - 2).unwrap();
        let request = Depart { from: A, to: B };
        for landing in [Cancel, Activate] {
            step(&mut c, &mut selected, request, Phase::Transit);
            for _ in 0..2 {
                step(&mut c, &mut selected, Ready, Phase::Ready);
            }
            step(&mut c, &mut selected, landing, Phase::Activated);
            for _ in 0..2 {
                step(&mut c, &mut selected, Acknowledge, Phase::Controlled);
            }
        }
        step(&mut c, &mut selected, Spend, Phase::Controlled);
        assert_eq!(c.spent_at().unwrap().point, B);
        refused(&mut c, selected, Spend);
    }

    #[test]
    fn activation_acknowledgment_and_single_spend_are_separate() {
        let mut c = Custody::default();
        let mut selected = A.branch;
        let outbound = Depart { from: A, to: B };
        refused(&mut c, selected, outbound);
        step(&mut c, &mut selected, Bind, Phase::Controlled);
        let issue = c.issued_at();
        refused(&mut c, selected, Bind);
        step(&mut c, &mut selected, outbound, Phase::Transit);
        assert_eq!(c.destination(), Some(B));
        assert_eq!(c.holder(), None);
        for cmd in [Activate, Spend, Acknowledge, outbound] {
            refused(&mut c, selected, cmd);
        }
        step(&mut c, &mut selected, Ready, Phase::Ready);
        step(&mut c, &mut selected, Ready, Phase::Ready);
        assert_eq!(c.holder(), None);
        refused(&mut c, selected, Spend);
        step(&mut c, &mut selected, Activate, Phase::Activated);
        assert_eq!(c.holder(), Some(B.branch));
        assert_eq!(selected, B.branch);
        for cmd in [Activate, Ready, Cancel, Spend, outbound] {
            refused(&mut c, selected, cmd);
        }
        step(&mut c, &mut selected, Acknowledge, Phase::Controlled);
        step(&mut c, &mut selected, Acknowledge, Phase::Controlled);
        step(&mut c, &mut selected, Spend, Phase::Controlled);
        let spent = c.spent_at().unwrap();
        assert_eq!(spent.point, B);
        refused(&mut c, selected, Spend);
        step(
            &mut c,
            &mut selected,
            Depart { from: B, to: A },
            Phase::Transit,
        );
        step(&mut c, &mut selected, Ready, Phase::Ready);
        step(&mut c, &mut selected, Activate, Phase::Activated);
        step(&mut c, &mut selected, Acknowledge, Phase::Controlled);
        assert_eq!(c.holder(), Some(A.branch));
        assert_eq!(c.issued_at(), issue);
        assert_eq!(c.spent_at(), Some(spent));
        refused(&mut c, selected, Spend);
    }

    #[test]
    fn stale_heads_or_failed_activation_keep_custody_pinned_until_cancel() {
        let mut c = Custody::default();
        let mut selected = A.branch;
        step(&mut c, &mut selected, Bind, Phase::Controlled);
        let old = |p: Point| Point {
            turn: p.turn - 1,
            ..p
        };
        for (from, to) in [(A, A), (old(A), B), (A, old(B)), (B, A)] {
            refused(&mut c, selected, Depart { from, to });
        }
        let trip = Depart { from: A, to: B };
        assert!(c.apply(trip, selected, live, 1).is_err());
        assert!(c.apply(trip, selected, live, u64::MAX - 2).is_err());
        for ready in [false, true] {
            step(&mut c, &mut selected, trip, Phase::Transit);
            if ready {
                step(&mut c, &mut selected, Ready, Phase::Ready);
            }
            let before = c.clone();
            for changed in [A, B] {
                let stale = |id| {
                    if id == changed.branch {
                        Some(old(changed))
                    } else {
                        live(id)
                    }
                };
                assert!(
                    c.apply(Activate, selected, stale, c.revision() + 1)
                        .is_err()
                );
                assert!(
                    c.validate(selected, |id| live(id).filter(|p| *p != changed))
                        .is_err()
                );
                assert_eq!(c, before);
            }
            step(&mut c, &mut selected, Cancel, Phase::Activated);
            assert_eq!(selected, A.branch);
            assert!(!c.controlled());
            refused(&mut c, selected, Spend);
            step(&mut c, &mut selected, Acknowledge, Phase::Controlled);
            assert!(c.spendable());
        }
    }

    #[test]
    fn travel_accepts_local_progress_only_under_control() {
        let mut c = Custody::default();
        let moved = Point {
            turn: A.turn + 1,
            ..A
        };
        let current = |id| {
            if id == A.branch {
                Some(moved)
            } else {
                live(id)
            }
        };
        c.apply(Bind, A.branch, live, 20).unwrap();
        c.apply(Spend, A.branch, current, 22).unwrap();
        c.apply(Depart { from: moved, to: B }, A.branch, current, 23)
            .unwrap();
        c.validate(A.branch, current).unwrap();
        assert_eq!(
            c.spent_at(),
            Some(Stamp {
                revision: 22,
                point: moved
            })
        );
        assert!(c.validate(A.branch, live).is_err());
        c.apply(Ready, A.branch, current, 24).unwrap();
        c.apply(Activate, A.branch, current, 25).unwrap();
        c.apply(Acknowledge, B.branch, current, 26).unwrap();
        c.validate(B.branch, current).unwrap();
        assert!(c.validate(B.branch, live).is_err());
    }

    #[test]
    fn only_the_acknowledged_holder_can_earn_a_payout_or_record_a_cut() {
        let mut c = Custody::default();
        c.apply(Bind, A.branch, live, 1).unwrap();
        c.apply(Depart { from: A, to: B }, A.branch, live, 2)
            .unwrap();
        c.apply(Ready, A.branch, live, 3).unwrap();
        c.apply(Activate, A.branch, live, 4).unwrap();
        c.apply(Acknowledge, B.branch, live, 6).unwrap();
        let payout = Point {
            turn: B.turn + 1,
            ..B
        };
        let now = Stamp {
            revision: 8,
            point: payout,
        };
        let check = |revision, point, advances| {
            c.check_events(
                BTreeMap::from([(revision, (point, advances))]),
                now,
                BTreeMap::new(),
            )
        };
        assert!(check(5, payout, true).is_err());
        assert!(check(5, A, false).is_err());
        assert!(check(7, A, false).is_err());
        assert!(check(7, payout, false).is_err());
        check(7, payout, true).unwrap();
        check(8, payout, false).unwrap();
    }

    #[test]
    fn rejects_malformed_receipts_even_for_past_trips() {
        use serde_json::json;
        let mut c = Custody::default();
        let mut selected = A.branch;
        step(&mut c, &mut selected, Bind, Phase::Controlled);
        step(
            &mut c,
            &mut selected,
            Depart { from: A, to: B },
            Phase::Transit,
        );
        step(&mut c, &mut selected, Ready, Phase::Ready);
        step(&mut c, &mut selected, Activate, Phase::Activated);
        step(&mut c, &mut selected, Acknowledge, Phase::Controlled);
        step(&mut c, &mut selected, Spend, Phase::Controlled);
        step(
            &mut c,
            &mut selected,
            Depart { from: B, to: A },
            Phase::Transit,
        );
        for (pointer, invalid) in [
            ("/issued/revision", json!(0)),
            ("/issued/point/branch", json!(3)),
            ("/ticket", json!("Absent")),
            ("/ticket/Spent/revision", json!(5)),
            ("/ticket/Spent/point/branch", json!(1)),
            ("/ticket/Spent/point/turn", json!(9)),
            ("/trips/0/to/turn", json!(7)),
            ("/trips/0/ready", json!(null)),
            ("/trips/0/landing/acknowledged", json!(null)),
            ("/trips/0/landing/revision", json!(3)),
            ("/trips/0/landing/cancelled", json!(true)),
            ("/trips/1/departure/revision", json!(6)),
            ("/trips/1/departure/revision", json!(u64::MAX)),
            ("/trips/1/to/branch", json!([1])),
            ("/trips/1/to/turn", json!(4)),
            ("/refresh", json!(8)),
        ] {
            let mut body = serde_json::to_value(&c).unwrap();
            *body.pointer_mut(pointer).unwrap() = invalid;
            if let Ok(mut corrupt) = serde_json::from_value::<Custody>(body) {
                assert!(corrupt.validate(selected, live).is_err(), "{pointer}");
                refused(&mut corrupt, selected, Ready);
            }
        }
    }
}
