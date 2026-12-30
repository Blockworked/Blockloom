//! Collision and display coverage of the published 16-cell mesh tiles.

use super::{
    Value, chunk_name,
    grid::{SECTION, TILE},
    json,
};
use std::collections::BTreeMap;

type Cell = [i32; 3];
pub(super) type Bounds = (Cell, Cell);

/// One bit per changed cell while a tile waits for physics.
struct Sites([u16; 256]);

impl Sites {
    fn mark(&mut self, cell: Cell) {
        let [x, y, z] = cell.map(|v| v.rem_euclid(TILE) as usize);
        self.0[z * 16 + y] |= 1 << x;
    }

    fn intersects(&self, tile: Cell, (lo, hi): Bounds) -> bool {
        let local =
            |cell: Cell| [0, 1, 2].map(|a| (cell[a] - tile[a] * TILE).clamp(0, TILE - 1) as usize);
        let a = local(lo);
        let b = local(hi);
        let mask = (u16::MAX << a[0]) & (u16::MAX >> (15 - b[0]));
        (a[2]..=b[2]).any(|z| (a[1]..=b[1]).any(|y| self.0[z * 16 + y] & mask != 0))
    }
}

#[derive(Default)]
struct Tile {
    data: u64,
    submitted: u64,
    installed: u64,
    fixed_tick: u64,
    solids: u32,
    draws: u32,
    queued: bool,
    changed: Option<Bounds>,
    sites: Option<Box<Sites>>,
}

#[derive(Default)]
pub(super) struct Coverage {
    pub epoch: u64,
    serial: u64,
    tiles: BTreeMap<Cell, Tile>,
}

pub(super) fn address(section: Cell, index: usize) -> Cell {
    [0, 1, 2].map(|a| section[a] * (SECTION / TILE) + ((index >> a) & 1) as i32)
}

impl Coverage {
    pub fn addresses(&self) -> impl Iterator<Item = Cell> + '_ {
        self.tiles.keys().copied()
    }

    pub fn reset(&mut self) {
        self.tiles.clear();
    }

    pub fn evict(&mut self, section: Cell) {
        for index in 0..8 {
            self.tiles.remove(&address(section, index));
        }
    }

    pub fn invalidate(
        &mut self,
        dirty: &[(Cell, u8)],
        changes: Option<Bounds>,
        sites: Option<&[Cell]>,
        revision: u64,
    ) {
        if self.epoch == 0 {
            return;
        }
        for &(page, mask) in dirty {
            for index in 0..8 {
                if mask & (1 << index) == 0 {
                    continue;
                }
                let at = address(page, index);
                let Some(tile) = self.tiles.get_mut(&at) else {
                    continue;
                };
                tile.queued = true;
                tile.data = revision;
                let (lo, hi) = changes.unwrap_or_else(|| {
                    let base = at.map(|c| c * TILE);
                    (base, base.map(|c| c + TILE - 1))
                });
                if sites.is_none() {
                    tile.sites = None;
                } else if tile.changed.is_none() {
                    tile.sites = Some(Box::new(Sites([0; 256])));
                }
                let (a, b) = tile.changed.get_or_insert((lo, hi));
                for axis in 0..3 {
                    a[axis] = a[axis].min(lo[axis]);
                    b[axis] = b[axis].max(hi[axis]);
                }
            }
        }
        for &cell in sites.unwrap_or_default() {
            let at = cell.map(|c| c.div_euclid(TILE));
            if let Some(bits) = self.tiles.get_mut(&at).and_then(|t| t.sites.as_mut()) {
                bits.mark(cell);
            }
        }
    }

    /// All solid groups in a tile share one revision, including an empty replacement.
    pub fn submit(&mut self, page: Cell, index: usize, data: u64) -> u64 {
        if self.epoch == 0 {
            return 0;
        }
        let tile = self.tiles.entry(address(page, index)).or_default();
        if tile.queued || tile.submitted == 0 {
            self.serial = self.serial.wrapping_add(1).max(1);
            tile.submitted = self.serial;
            tile.data = data;
            tile.queued = false;
        }
        tile.solids = 0;
        tile.draws = 0;
        tile.submitted
    }

    pub fn member(&mut self, page: Cell, index: usize, solid: bool) {
        if let Some(tile) = self.tiles.get_mut(&address(page, index)) {
            tile.draws += 1;
            tile.solids += u32::from(solid);
        }
    }

    pub fn covers(
        &mut self,
        page: Cell,
        sweep: Bounds,
        check: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> bool {
        let lo = sweep.0.map(|c| c.div_euclid(TILE));
        let hi = sweep.1.map(|c| c.div_euclid(TILE));
        let mut covered = true;
        for i in 0..8 {
            let at = address(page, i);
            if (0..3).all(|a| (lo[a]..=hi[a]).contains(&at[a])) {
                covered &= self.ready(at, sweep, check);
            }
        }
        covered
    }

    pub fn ready(
        &mut self,
        at: Cell,
        sweep: Bounds,
        check: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> bool {
        self.pending(at, std::iter::once(sweep), check).is_none()
    }

    /// Check several sweeps in one tile with at most one host read.
    pub fn pending(
        &mut self,
        at: Cell,
        mut sweeps: impl Iterator<Item = Bounds>,
        check: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> Option<Bounds> {
        let Some(tile) = self.tiles.get_mut(&at) else {
            return sweeps.next();
        };
        if !tile.queued {
            if tile.installed == tile.submitted {
                return None;
            }
            let request = json!({"epoch":self.epoch,"group":chunk_name(at,None,None),
                "revision":tile.submitted,"count":tile.solids});
            if let Some(answer) = check(&request)
                && Self::accept(tile, &request, &answer)
            {
                return None;
            }
        }
        // Installed support remains valid outside the edited cells.
        sweeps.find(|&sweep| {
            tile.installed == 0
                || (tile.sites.as_ref().is_none_or(|s| s.intersects(at, sweep))
                    && tile.changed.is_none_or(|(lo, hi)| {
                        (0..3).all(|a| hi[a] >= sweep.0[a] && lo[a] <= sweep.1[a])
                    }))
        })
    }

    /// A partial support receipt cannot qualify the surface of a whole tile.
    pub fn inspect(&mut self, at: Cell, check: &mut impl FnMut(&Value) -> Option<Value>) -> Value {
        let Some(tile) = self.tiles.get_mut(&at) else {
            return json!({"status":"unpublished"});
        };
        if tile.queued || tile.submitted == 0 {
            return json!({"status":"queued"});
        }
        let page = at.map(|v| v.div_euclid(SECTION / TILE));
        let request = json!({"epoch":self.epoch,"group":chunk_name(at,None,None),
            "revision":tile.submitted,"count":tile.solids,
            "display":{"count":tile.draws,"cover":crate::lod_far::handoff::group(page)}});
        let Some(answer) = check(&request) else {
            return json!({"status":"unavailable"});
        };
        let fixed = Self::accept(tile, &request, &answer);
        display(&request, &answer, fixed)
    }

    fn accept(tile: &mut Tile, request: &Value, answer: &Value) -> bool {
        let tick = answer["tick"].as_u64().unwrap_or(0);
        if answer["ready"] != true
            || tick == 0
            || tick < tile.fixed_tick
            || ["epoch", "revision", "group"]
                .iter()
                .any(|k| answer[*k] != request[*k])
        {
            return false;
        }
        tile.installed = tile.submitted;
        tile.fixed_tick = tick;
        tile.changed = None;
        tile.sites = None;
        true
    }

    /// Recheck the complete group, including an empty replacement, at the current tick.
    pub fn confirm(
        &mut self,
        at: Cell,
        mut check: impl FnMut(&Value) -> Option<Value>,
    ) -> Option<(u64, u64)> {
        let tile = self.tiles.get_mut(&at)?;
        if tile.queued || tile.submitted == 0 {
            return None;
        }
        let request = json!({"epoch":self.epoch,"group":chunk_name(at,None,None),
            "revision":tile.submitted,"count":tile.solids});
        let answer = check(&request)?;
        Self::accept(tile, &request, &answer).then_some((tile.installed, tile.fixed_tick))
    }

    pub fn submitted(&self, at: Cell) -> u64 {
        self.tiles.get(&at).map_or(0, |t| t.submitted)
    }

    pub fn committed(
        &mut self,
        at: Cell,
        check: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> Option<(u64, u64)> {
        let min = at.map(|v| v * TILE);
        self.ready(at, (min, min.map(|v| v + TILE - 1)), check);
        // An older collider can still support a narrow sweep outside a changed cell.
        let tile = self.tiles.get(&at)?;
        (!tile.queued && tile.submitted != 0 && tile.submitted == tile.installed)
            .then_some((tile.installed, tile.fixed_tick))
    }

    /// A solver contact names a collider already installed in the physics world.
    pub fn accepts_contact(&self, at: Cell, incarnation: u64, revision: u64) -> bool {
        incarnation == self.epoch.max(1)
            && (self.epoch == 0
                || self.tiles.get(&at).is_some_and(|tile| {
                    !tile.queued && tile.solids > 0 && tile.submitted == revision
                }))
    }

    pub fn status(&self, at: Cell) -> Value {
        let Some(tile) = self.tiles.get(&at) else {
            return Value::Null;
        };
        json!({"epoch":self.epoch,"data_revision":tile.data,
            "submitted":tile.submitted,"installed":tile.installed,
            "fixed_tick":tile.fixed_tick,"solids":tile.solids,"draws":tile.draws,
            "queued":tile.queued,"changed":tile.changed})
    }
}

pub(super) fn display(request: &Value, answer: &Value, fixed: bool) -> Value {
    let display = &answer["display"];
    let frame = display["frame"].as_u64().unwrap_or_default();
    let mut status = display["status"].as_str().unwrap_or("unavailable");
    if ["epoch", "revision", "group", "incarnation"]
        .iter()
        .any(|k| answer[*k] != request[*k])
        || status == "ready" && (frame == 0 || display["count"] != request["display"]["count"])
    {
        status = "stale";
    }
    json!({"status":status,"frame":frame,"fixed":fixed,"group":request["group"],
        "count":request["display"]["count"],"revision":request["revision"]})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contact_requires_a_live_solid_publication() {
        let mut c = Coverage {
            epoch: 3,
            ..Coverage::default()
        };
        let page = [-1, 0, 0];
        let at = address(page, 1);
        let rev = c.submit(page, 1, 2);
        assert!(!c.accepts_contact(at, 3, rev));
        c.member(page, 1, true);
        assert!(c.accepts_contact(at, 3, rev));
        assert!(!c.accepts_contact(at, 2, rev));
        c.invalidate(&[(page, 2)], None, None, 3);
        assert!(!c.accepts_contact(at, 3, rev));
        let next = c.submit(page, 1, 3);
        c.member(page, 1, true);
        assert_ne!(rev, next);
        assert!(!c.accepts_contact(at, 3, rev));
        assert!(c.accepts_contact(at, 3, next));
        c.evict(page);
        assert!(!c.accepts_contact(at, 3, next));
    }

    #[test]
    fn signed_seam_and_stale_replies_do_not_release_unpublished_cells() {
        let mut coverage = Coverage {
            epoch: 7,
            ..Default::default()
        };
        let left = [-1, 0, 0];
        let right = [0; 3];
        let sweep = ([-1, 0, 3], [0, 3, 4]);
        let mut ack = |req: &Value| {
            Some(
                json!({"epoch":7,"tick":12,"revision":req["revision"],"group":req["group"],"ready":true}),
            )
        };
        coverage.submit(left, 1, 1);
        coverage.member(left, 1, true);
        coverage.member(left, 1, true);
        assert!(coverage.covers(left, sweep, &mut |request| {
            assert_eq!(request["group"], "chunk/-1/0/0");
            assert_eq!(request["count"], 2);
            ack(request)
        }));
        assert!(!coverage.covers(right, sweep, &mut ack));
        let old = coverage.submit(right, 0, 1);
        assert!(coverage.covers(right, sweep, &mut ack));
        let far = [12, 0, 4];
        coverage.invalidate(&[(right, 1)], Some((far, far)), Some(&[far]), 2);
        assert!(coverage.covers(right, sweep, &mut |_| panic!("still queued")));
        assert!(!coverage.covers(right, (far, far), &mut ack));
        let replacement = coverage.submit(right, 0, 2);
        assert!(replacement > old);
        assert!(coverage.covers(right, sweep, &mut |_| None));
        let near = [0, 0, 4];
        coverage.invalidate(&[(right, 1)], Some((near, near)), Some(&[near]), 3);
        coverage.submit(right, 0, 3);
        assert!(!coverage.covers(right,sweep,&mut |r| {
            assert_ne!(r["revision"],replacement);
            Some(json!({"epoch":7,"tick":11,"revision":r["revision"],"group":r["group"],"ready":true}))
        }));
        assert!(!coverage.covers(right, sweep, &mut |r| Some(
            json!({"epoch":7,"tick":14,"revision":replacement,"group":r["group"],"ready":true})
        )));
        assert!(!coverage.covers(right, (far, far), &mut |r| Some(
            json!({"epoch":6,"tick":14,"revision":r["revision"],"group":r["group"],"ready":true})
        )));
        assert!(!coverage.covers(right, sweep, &mut |_| None));
        assert!(coverage.covers(right, sweep, &mut ack));
        coverage.evict(right);
        assert!(!coverage.covers(right, sweep, &mut ack));
        assert!(coverage.submit(right, 0, 3) > replacement);
        coverage.reset();
        assert!(!coverage.covers(left, sweep, &mut ack));
    }
}
