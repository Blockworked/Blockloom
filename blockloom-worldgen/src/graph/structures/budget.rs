//! Conservative stamp work for one cubic page, before any terrain sampling.
use super::{Graph, Piece, Places};
use crate::graph::{P, Positions, Q};
use serde::Serialize;

const SIDE: u64 = crate::SIDE as u64;
const MAX_CANDIDATES: u64 = 4 * SIDE * SIDE;
const MAX_VISITS: u64 = 8 * SIDE * SIDE * SIDE;

#[derive(Serialize)]
pub(in crate::graph) struct Budget {
    candidates: u64,
    cell_visits: u64,
    max_candidates: u64,
    max_cell_visits: u64,
}

fn lattice(side: u64, spacing: i32) -> u64 {
    // Positions grids read one extra band for jitter on both sides.
    let rows = side.div_ceil(spacing as u64) + 3;
    rows.saturating_mul(rows)
}

impl Graph {
    fn candidates_for(&self, q: usize, side: u64, remaining: &mut usize) -> u64 {
        if *remaining == 0 {
            return u64::MAX;
        }
        *remaining -= 1;
        match &self.q[q] {
            Q::Grid { spacing, .. } => lattice(side, *spacing),
            Q::Row { spacing, .. } => side.div_ceil(*spacing as u64) + 3,
            Q::List(items) => items.len() as u64,
            Q::Field { of, .. } | Q::Occurrence { of, .. } | Q::Offset(of, _) => {
                self.candidates_for(*of, side, remaining)
            }
            Q::Jitter(of, by, _) => {
                let pad = by[0].abs().max(by[2].abs()).ceil() as u64;
                self.candidates_for(*of, side + 2 * pad, remaining)
            }
            Q::Clusters {
                around,
                cluster,
                reach,
            } => {
                let diameter = 2 * *reach as u64;
                let parents = self.candidates_for(*around, side + diameter, remaining);
                let children = self.candidates_for(*cluster, side.min(diameter + 1), remaining);
                parents.saturating_mul(1u64.saturating_add(children))
            }
            Q::Union(ids) => ids.iter().fold(0u64, |count, &id| {
                count.saturating_add(self.candidates_for(id, side, remaining))
            }),
        }
    }

    fn prop_cells(&self, prop: usize) -> u64 {
        match &self.p[prop] {
            P::Prefab(pick) => pick.stamp_size(),
            P::Weighted(options) => options
                .iter()
                .map(|&(_, p)| self.prop_cells(p))
                .max()
                .unwrap_or(0),
            _ => 0,
        }
    }

    pub(in crate::graph) fn stamp_budget(&self) -> Result<Option<Budget>, String> {
        let mut candidates = 0u64;
        let mut visits = 0u64;
        let mut remaining = crate::graph::MAX_NODES;
        let mut add = |kind: &str, index: usize, count: u64, entries: u64| {
            candidates = candidates.saturating_add(count);
            visits = visits.saturating_add(count.saturating_mul(entries));
            if candidates > MAX_CANDIDATES || visits > MAX_VISITS {
                return Err(format!(
                    "Stamp budget exceeded at {kind} {} ({candidates} candidates, {visits} cell visits): reduce points, reach or stamp size to fit {MAX_CANDIDATES} candidates and {MAX_VISITS} visits per page",
                    index + 1
                ));
            }
            Ok(())
        };
        for (i, rule) in self.structures.rules.iter().enumerate() {
            let entries: u64 = rule
                .pieces
                .iter()
                .map(|p| match p {
                    Piece::Prefab { pick, .. } => pick.stamp_size(),
                    _ => 0,
                })
                .sum();
            if entries == 0 {
                continue;
            }
            let side = SIDE + 2 * rule.radius() as u64;
            let count = match &rule.places {
                Places::Points(points) => points.len() as u64,
                Places::Spacing(spacing) => (side.div_ceil(*spacing as u64) + 1).pow(2),
                Places::Tree(q) => self.candidates_for(*q, side, &mut remaining),
            };
            add("structure", i, count, entries)?;
        }
        let mut floors = None;
        for (i, rule) in self.biomes.iter().flat_map(|b| &b.props).enumerate() {
            let entries = self.prop_cells(rule.prop);
            if entries == 0 {
                continue;
            }
            let side = SIDE + 2 * rule.extent as u64;
            let count = match &rule.positions {
                Positions::Grid { spacing, .. } => lattice(side, *spacing),
                Positions::List(points) => points.len() as u64,
                Positions::Tree(q) => self.candidates_for(*q, side, &mut remaining),
            };
            let height = *floors.get_or_insert_with(|| {
                let (lo, hi) = self.props_span();
                // A floor needs one solid cell followed by air.
                (SIDE + 1 + lo.min(0).unsigned_abs() + hi.max(0) as u64).div_ceil(2)
            });
            add("prop", i, count, entries.saturating_mul(height))?;
        }
        Ok((candidates > 0).then_some(Budget {
            candidates,
            cell_visits: visits,
            max_candidates: MAX_CANDIDATES,
            max_cell_visits: MAX_VISITS,
        }))
    }
}
