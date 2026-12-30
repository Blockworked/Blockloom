//! Bounded diagnostics from the same pages a graph preview actually samples.

use super::{Graph, Matter, Piece, Plan, placed};
use serde_json::{Value, json};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

const PAGE_LIMIT: usize = 4096;
const PLAN_LIMIT: usize = 32;
const FILE_LIMIT: usize = 64;
type Cell = [i32; 3];
type Bounds = (Cell, Cell);

#[derive(Default)]
struct Claims {
    placed: u64,
    cleared: u64,
    blocked: u64,
    blocked_clears: u64,
}

#[derive(Default)]
pub(in crate::graph) struct Inspection {
    region: Bounds,
    clip: Bounds,
    seen: BTreeSet<Cell>,
    pages: u64,
    samples: u64,
    entries: BTreeMap<(usize, [i64; 3], u64), (Plan, Claims)>,
    truncated: bool,
}

impl Inspection {
    pub(in crate::graph) fn generated(&mut self, samples: u64) {
        self.pages += 1;
        self.samples += samples;
    }

    pub(super) fn start_page(&mut self, (lo, hi): Bounds) -> bool {
        // A skinny preview can evict and reread the same page.
        if self.seen.len() >= PAGE_LIMIT {
            self.truncated = true;
            return false;
        }
        self.clip = (
            [0, 1, 2].map(|i| lo[i].max(self.region.0[i])),
            [0, 1, 2].map(|i| hi[i].min(self.region.1[i])),
        );
        self.seen.insert(lo)
    }

    pub(super) fn record(&mut self, plan: Plan, cell: Cell, block: Matter, accepted: bool) {
        let (lo, hi) = self.clip;
        if (0..3).any(|i| !(lo[i]..=hi[i]).contains(&cell[i])) {
            return;
        }
        let key = (plan.rule, plan.anchor, plan.id);
        if self.entries.len() >= PLAN_LIMIT && !self.entries.contains_key(&key) {
            self.truncated = true;
            return;
        }
        let (_, stats) = self
            .entries
            .entry(key)
            .or_insert_with(|| (plan, Claims::default()));
        if !accepted {
            stats.blocked += 1;
            stats.blocked_clears += u64::from(block == 0);
        } else if block == 0 {
            stats.cleared += 1;
        } else {
            stats.placed += 1;
        }
    }
}

impl Graph {
    /// Keeps count of what structures do inside these cells from now on.
    pub fn inspect_plans(&mut self, lo: Cell, hi: Cell) {
        self.inspection = Some(Mutex::new(Inspection {
            region: (lo, hi),
            ..Default::default()
        }));
    }

    /// What `inspect_plans` counted.
    pub fn plan_report(&self) -> Value {
        let Some(inspection) = &self.inspection else {
            return Value::Null;
        };
        let data = inspection.lock().unwrap();
        let mut entries: Vec<_> = data.entries.values().collect();
        entries.sort_by_key(|(p, _)| {
            (
                Reverse(self.structures.rules[p.rule].priority),
                p.rule,
                p.anchor,
                p.id,
            )
        });
        let mut remaining = FILE_LIMIT;
        let mut truncated = data.truncated;
        let mut plans = Vec::new();
        for (plan, claims) in entries {
            let rule = &self.structures.rules[plan.rule];
            let (lo, hi) = placed(plan.anchor, plan.turn, rule.lo, rule.hi);
            let mut sources = Vec::new();
            for (index, piece) in rule.pieces.iter().enumerate() {
                if let Piece::Prefab { at, pick } = piece {
                    if remaining == 0 {
                        truncated = true;
                        break;
                    }
                    remaining -= 1;
                    let (origin, _) = placed(plan.anchor, plan.turn, *at, *at);
                    let mut item = pick.source(plan.id as u32, plan.turn);
                    item["pivot"] = json!(origin);
                    item["piece"] = json!(index);
                    sources.push(item);
                }
            }
            plans.push(json!({
                "id":format!("{:016x}",plan.id), "rule":plan.rule,
                "priority":rule.priority,"replace":rule.replace,
                "anchor":plan.anchor,"turns":(4-plan.turn)%4,"from":lo,"to":hi,
                "placed":claims.placed,"cleared":claims.cleared,
                "blocked":claims.blocked,"blocked_clears":claims.blocked_clears,
                "sources":sources,
            }));
        }
        json!({
            "pages":data.pages, "samples":data.samples,
            "nodes":self.nodes(),"plans":plans,"truncated":truncated,
            "stamp_budget":self.stamp_budget().ok().flatten(),
        })
    }
}
