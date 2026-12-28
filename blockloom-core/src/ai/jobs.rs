//! Jobs and spots that only one character can have at a time: a loom, a
//! seat, a guard post. A [`JobSpotSpec`] marks the actor; the [`Board`] is
//! the one writer of who holds what. Workers only ask, let go and finish.
//!
//! Every grant gets a claim that no other grant in the run shares, so an old
//! worker's late finish, or the same worker's finish for an earlier turn, is
//! refused instead of paying twice. A tick's orders are settled together:
//! what others called off first, then each worker's own orders as given, then
//! free spots go by priority, then who asked first, then id.

use blockloom_schema_derive::Schema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Marks an actor as somewhere one character at a time can work, sit or
/// stand guard.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, Schema)]
#[serde(default)]
pub struct JobSpotSpec {
    /// What characters ask for. Spots with the same job stand in for each
    /// other. Empty uses the actor's name.
    pub job: String,
    /// Takes nobody new while on. Whoever has it keeps it.
    pub closed: bool,
    /// Sent to this actor each time a job here is finished, exactly once for
    /// each. Empty sends nothing.
    #[schema(label = "Message when finished")]
    pub finished: String,
}

impl JobSpotSpec {
    pub fn normalize(&mut self) {
        self.job = self.job.trim().to_owned();
        self.finished = self.finished.trim().to_owned();
    }

    /// The job as asked for, whatever its case.
    pub fn key(&self, actor_name: &str) -> String {
        let job = self.job.trim();
        if job.is_empty() { actor_name } else { job }
            .trim()
            .to_lowercase()
    }
}

/// A spot in the world this tick.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotNow<'a> {
    pub id: &'a str,
    /// Changes when the actor is replaced, even under the same id.
    pub life: u64,
    pub job: String,
    pub closed: bool,
    pub at: [f32; 3],
}

/// What someone asked the board to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    Claim {
        worker: String,
        job: String,
        priority: f64,
        /// Ticks to wait for a free spot; 0 takes one now or not at all.
        wait: u64,
    },
    /// `worker` lets go of its spot and stops asking, on `by`'s word.
    Release { worker: String, by: String },
    /// `worker` finished the job under `claim`; empty is the one it holds.
    Finish { worker: String, claim: String },
}

/// An accepted finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub spot: String,
    pub worker: String,
}

/// The claim a worker holds.
#[derive(Debug, Clone, PartialEq)]
struct Held {
    spot: String,
    job: String,
    claim: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Ask {
    job: String,
    priority: f64,
    since: u64,
    left: u64,
}

#[derive(Debug, Clone, Default)]
struct Worker {
    life: u64,
    held: Option<Held>,
    ask: Option<Ask>,
    /// Whether its last finish counted.
    finished: bool,
}

#[derive(Debug, Clone, Default)]
struct Spot {
    life: u64,
    job: String,
    closed: bool,
    at: [f32; 3],
    holder: Option<String>,
    last: String,
}

/// Who holds which spot. Forget it with the run.
#[derive(Debug, Clone, Default)]
pub struct Board {
    tick: u64,
    /// Grants made this run: the number in each claim, never used again.
    grants: u64,
    spots: BTreeMap<String, Spot>,
    workers: BTreeMap<String, Worker>,
}

impl Board {
    /// Nothing to publish or settle.
    pub fn is_empty(&self) -> bool {
        self.spots.is_empty() && self.workers.is_empty()
    }

    /// Settles one fixed tick. `worker` gives a living worker's lifetime and
    /// place, or `None` for one that left the world.
    pub fn step(
        &mut self,
        spots: &[SpotNow],
        worker: impl Fn(&str) -> Option<(u64, [f32; 3])>,
        orders: &[Order],
    ) -> Vec<Finished> {
        self.tick += 1;
        self.sync(spots, &worker);
        // Called off by somebody else: this beats a finish on the same tick,
        // and leaves alone what the worker asks for afterwards.
        let mut called_off: HashMap<&str, usize> = HashMap::new();
        for (i, order) in orders.iter().enumerate() {
            if let Order::Release { worker, by } = order
                && worker != by
            {
                self.let_go(worker);
                called_off.insert(worker, i);
            }
        }
        let mut done = Vec::new();
        for (i, order) in orders.iter().enumerate() {
            match order {
                Order::Release { worker, by } if worker == by => self.let_go(worker),
                Order::Release { .. } => {}
                Order::Finish { worker, claim } => done.extend(self.finish(worker, claim)),
                Order::Claim {
                    worker: who,
                    job,
                    priority,
                    wait,
                } => {
                    if called_off.get(who.as_str()).is_some_and(|off| i < *off) {
                        continue;
                    }
                    if let Some((life, _)) = worker(who) {
                        self.ask(who, life, job, *priority, *wait);
                    }
                }
            }
        }
        self.grant(&worker);
        self.age();
        done
    }

    /// Drops spots and workers that left or were replaced, with every claim
    /// they were part of.
    fn sync(&mut self, spots: &[SpotNow], worker: &impl Fn(&str) -> Option<(u64, [f32; 3])>) {
        let mut seen = 0;
        for now in spots {
            let spot = self.spots.entry(now.id.to_string()).or_default();
            if spot.life != now.life {
                *spot = Spot {
                    life: now.life,
                    ..Spot::default()
                };
            }
            if spot.job != now.job {
                spot.job.clone_from(&now.job);
            }
            spot.closed = now.closed;
            spot.at = now.at;
            seen += 1;
        }
        if seen != self.spots.len() {
            self.spots
                .retain(|id, _| spots.iter().any(|now| now.id == id));
        }
        self.workers.retain(|id, w| {
            let here = worker(id).is_some_and(|(life, _)| life == w.life);
            if !here
                && let Some(held) = &w.held
                && let Some(spot) = self.spots.get_mut(&held.spot)
                && spot.holder.as_deref() == Some(id)
            {
                spot.holder = None;
            }
            here
        });
        for (id, w) in &mut self.workers {
            if let Some(held) = &w.held
                && self
                    .spots
                    .get(&held.spot)
                    .is_none_or(|spot| spot.holder.as_ref() != Some(id))
            {
                w.held = None;
            }
        }
    }

    fn let_go(&mut self, worker: &str) {
        let Some(w) = self.workers.get_mut(worker) else {
            return;
        };
        w.ask = None;
        if let Some(held) = w.held.take()
            && let Some(spot) = self.spots.get_mut(&held.spot)
        {
            spot.holder = None;
        }
    }

    fn finish(&mut self, worker: &str, claim: &str) -> Option<Finished> {
        let w = self.workers.get_mut(worker)?;
        w.finished = w
            .held
            .as_ref()
            .is_some_and(|held| claim.is_empty() || held.claim == claim);
        if !w.finished {
            return None;
        }
        // Cleared before anyone hears of it, so a second finish finds nothing.
        let held = w.held.take()?;
        let spot = self.spots.get_mut(&held.spot)?;
        spot.holder = None;
        worker.clone_into(&mut spot.last);
        Some(Finished {
            spot: held.spot,
            worker: worker.to_string(),
        })
    }

    fn ask(&mut self, worker: &str, life: u64, job: &str, priority: f64, wait: u64) {
        let job = job.trim().to_lowercase();
        let has = |w: &Worker| w.held.as_ref().is_some_and(|held| held.job == job);
        if self.workers.get(worker).is_some_and(has) {
            return;
        }
        // One job at a time.
        if self.workers.get(worker).is_some_and(|w| w.held.is_some()) {
            self.let_go(worker);
        }
        let w = self.workers.entry(worker.to_string()).or_default();
        w.life = life;
        let priority = if priority.is_finite() { priority } else { 0.0 };
        // Asking again for the same job keeps the place in the queue.
        let since = match &w.ask {
            Some(ask) if ask.job == job => ask.since,
            _ => self.tick,
        };
        w.ask = Some(Ask {
            job,
            priority,
            since,
            left: wait,
        });
    }

    fn grant(&mut self, worker: &impl Fn(&str) -> Option<(u64, [f32; 3])>) {
        let mut free: HashMap<&str, Vec<(&String, [f32; 3])>> = HashMap::new();
        for (id, spot) in &self.spots {
            if spot.holder.is_none() && !spot.closed {
                free.entry(&spot.job).or_default().push((id, spot.at));
            }
        }
        if free.is_empty() {
            return;
        }
        let mut asks: Vec<(&String, &Ask)> = self
            .workers
            .iter()
            .filter_map(|(id, w)| Some((id, w.ask.as_ref()?)))
            .filter(|(_, ask)| free.contains_key(ask.job.as_str()))
            .collect();
        asks.sort_by(|(a, x), (b, y)| {
            y.priority
                .total_cmp(&x.priority)
                .then(x.since.cmp(&y.since))
                .then_with(|| a.cmp(b))
        });
        let mut grants = Vec::new();
        for (id, ask) in asks {
            let Some(open) = free.get_mut(ask.job.as_str()).filter(|o| !o.is_empty()) else {
                continue;
            };
            let Some((_, from)) = worker(id) else {
                continue;
            };
            let far = |at: &[f32; 3]| -> f32 { (0..3).map(|i| (at[i] - from[i]).powi(2)).sum() };
            // In id order already, so the first of equals is the lowest id.
            let nearest = (0..open.len())
                .min_by(|a, b| far(&open[*a].1).total_cmp(&far(&open[*b].1)))
                .unwrap_or(0);
            grants.push((id.clone(), open.remove(nearest).0.clone()));
        }
        for (id, at) in grants {
            self.grants += 1;
            let (Some(w), Some(spot)) = (self.workers.get_mut(&id), self.spots.get_mut(&at)) else {
                continue;
            };
            let Some(ask) = w.ask.take() else {
                continue;
            };
            w.held = Some(Held {
                claim: format!("{at}#{}", self.grants),
                spot: at,
                job: ask.job,
            });
            spot.holder = Some(id);
        }
    }

    fn age(&mut self) {
        for w in self.workers.values_mut() {
            if let Some(ask) = &mut w.ask {
                if ask.left == 0 {
                    w.ask = None;
                } else {
                    ask.left -= 1;
                }
            }
        }
    }

    /// Fills what blocks read, reusing what is there.
    pub fn publish(&self, out: &mut JobSense) {
        out.workers.retain(|id, _| self.workers.contains_key(id));
        out.spots.retain(|id, _| self.spots.contains_key(id));
        for (id, w) in &self.workers {
            let now = out.workers.entry(id.clone()).or_default();
            let (spot, claim) = w
                .held
                .as_ref()
                .map_or(("", ""), |held| (&held.spot, &held.claim));
            set(&mut now.spot, spot);
            set(&mut now.claim, claim);
            now.waiting = w.ask.is_some();
            now.finished = w.finished;
        }
        for (id, spot) in &self.spots {
            let now = out.spots.entry(id.clone()).or_default();
            set(&mut now.worker, spot.holder.as_deref().unwrap_or_default());
            set(&mut now.last, &spot.last);
        }
    }

    /// Why `worker` is still waiting, for the inspector: the job, and who has
    /// each spot that does it.
    pub fn waiting(&self, worker: &str) -> Option<Waiting<'_>> {
        let ask = self.workers.get(worker)?.ask.as_ref()?;
        Some(Waiting {
            job: &ask.job,
            holders: self
                .spots
                .iter()
                .filter(|(_, spot)| spot.job == ask.job)
                .map(|(id, spot)| (id.as_str(), spot.holder.as_deref(), spot.closed))
                .collect(),
        })
    }

    /// Who holds `spot`.
    pub fn holder(&self, spot: &str) -> Option<&str> {
        self.spots.get(spot)?.holder.as_deref()
    }

    /// The spot `worker` holds.
    pub fn held(&self, worker: &str) -> Option<&str> {
        Some(&self.workers.get(worker)?.held.as_ref()?.spot)
    }
}

/// A request nobody could fill yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting<'a> {
    pub job: &'a str,
    /// Each spot with that job: its id, who has it, and whether it is closed.
    pub holders: Vec<(&'a str, Option<&'a str>, bool)>,
}

fn set(slot: &mut String, value: &str) {
    if slot != value {
        value.clone_into(slot);
    }
}

/// The board as blocks and scripts read it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobSense {
    pub workers: HashMap<String, WorkerSense>,
    pub spots: HashMap<String, SpotSense>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkerSense {
    /// The spot it has, by id, or empty.
    pub spot: String,
    /// The claim it holds that spot under, or empty.
    pub claim: String,
    pub waiting: bool,
    pub finished: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpotSense {
    /// Who has it, by id, or empty.
    pub worker: String,
    /// Who last finished a job here, by id, or empty.
    pub last: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loom(id: &'static str, life: u64, x: f32) -> SpotNow<'static> {
        SpotNow {
            id,
            life,
            job: "loom".into(),
            closed: false,
            at: [x, 0.0, 0.0],
        }
    }

    fn everyone(_: &str) -> Option<(u64, [f32; 3])> {
        Some((1, [0.0; 3]))
    }

    fn claim(worker: &str, priority: f64) -> Order {
        Order::Claim {
            worker: worker.into(),
            job: "Loom".into(),
            priority,
            wait: 1000,
        }
    }

    fn release(worker: &str, by: &str) -> Order {
        Order::Release {
            worker: worker.into(),
            by: by.into(),
        }
    }

    fn finish(worker: &str, claim: &str) -> Order {
        Order::Finish {
            worker: worker.into(),
            claim: claim.into(),
        }
    }

    fn sense(board: &Board) -> JobSense {
        let mut out = JobSense::default();
        board.publish(&mut out);
        out
    }

    fn claim_of(board: &Board, worker: &str) -> String {
        sense(board).workers[worker].claim.clone()
    }

    /// The study's tape: Ada is called away, Bo takes over, Ada's late finish
    /// is refused and the cloth is Bo's, once. In either order of actors.
    #[test]
    fn one_cloth_and_it_is_bos() {
        let looms = [loom("loom", 7, 0.0)];
        for flip in [false, true] {
            let mut board = Board::default();
            let mut first = vec![claim("ada", 0.0), claim("bo", 0.0)];
            if flip {
                first.reverse();
            }
            board.step(&looms, everyone, &first);
            assert_eq!(board.held("ada"), Some("loom"));
            assert_eq!(
                board.waiting("bo").unwrap().holders,
                [("loom", Some("ada"), false)]
            );
            let old = claim_of(&board, "ada");
            for _ in 1..3 {
                board.step(&looms, everyone, &[]);
            }
            board.step(&looms, everyone, &[release("ada", "alarm")]);
            assert_eq!(board.held("bo"), Some("loom"));
            assert!(
                board
                    .step(&looms, everyone, &[finish("ada", &old)])
                    .is_empty()
            );
            assert!(!sense(&board).workers["ada"].finished);
            let cloth = board.step(&looms, everyone, &[finish("bo", "")]);
            assert_eq!(
                cloth,
                [Finished {
                    spot: "loom".into(),
                    worker: "bo".into()
                }]
            );
            assert_eq!(sense(&board).spots["loom"].last, "bo");
            // Trying again pays nothing.
            assert!(board.step(&looms, everyone, &[finish("bo", "")]).is_empty());
            assert!(!sense(&board).workers["bo"].finished);
        }
    }

    /// Checking only who holds the spot would pay for this one.
    #[test]
    fn a_finish_from_an_earlier_turn_of_the_same_worker_is_refused() {
        let looms = [loom("loom", 7, 0.0)];
        let mut board = Board::default();
        board.step(&looms, everyone, &[claim("ada", 0.0)]);
        let first = claim_of(&board, "ada");
        board.step(&looms, everyone, &[release("ada", "ada")]);
        board.step(&looms, everyone, &[claim("ada", 0.0)]);
        let second = claim_of(&board, "ada");
        assert_ne!(first, second);
        assert!(
            board
                .step(&looms, everyone, &[finish("ada", &first)])
                .is_empty()
        );
        assert_eq!(board.held("ada"), Some("loom"), "still hers");
        assert_eq!(
            board
                .step(&looms, everyone, &[finish("ada", &second)])
                .len(),
            1
        );
    }

    #[test]
    fn priority_then_age_then_id_and_nobody_is_pushed_off() {
        let looms = [loom("loom", 7, 0.0)];
        let mut board = Board::default();
        board.step(&looms, everyone, &[claim("holder", 0.0)]);
        board.step(&looms, everyone, &[claim("zoe", 1.0)]);
        board.step(
            &looms,
            everyone,
            &[claim("cy", 1.0), claim("bo", 1.0), claim("ada", 5.0)],
        );
        assert_eq!(board.held("holder"), Some("loom"));
        for next in ["ada", "zoe", "bo", "cy"] {
            let now = sense(&board).spots["loom"].worker.clone();
            board.step(&looms, everyone, &[release(&now, &now)]);
            assert_eq!(board.held(next), Some("loom"));
        }
    }

    #[test]
    fn being_called_off_beats_a_finish_but_not_a_later_request() {
        let looms = [loom("loom", 7, 0.0)];
        let mut board = Board::default();
        board.step(&looms, everyone, &[claim("ada", 0.0)]);
        let done = board.step(
            &looms,
            everyone,
            &[
                finish("ada", ""),
                release("ada", "alarm"),
                claim("ada", 0.0),
            ],
        );
        assert!(done.is_empty());
        assert_eq!(board.held("ada"), Some("loom"), "asked again afterwards");
        // Her own finish then letting go is finished first, as she wrote it.
        let done = board.step(
            &looms,
            everyone,
            &[finish("ada", ""), release("ada", "ada")],
        );
        assert_eq!(done.len(), 1);
    }

    #[test]
    fn replaced_looms_and_missing_workers_leave_no_claims_behind() {
        let mut board = Board::default();
        board.step(&[loom("loom", 7, 0.0)], everyone, &[claim("ada", 0.0)]);
        let old = claim_of(&board, "ada");
        // A new loom under the same id is nobody's.
        board.step(&[loom("loom", 8, 0.0)], everyone, &[]);
        assert_eq!(board.held("ada"), None);
        board.step(&[loom("loom", 8, 0.0)], everyone, &[claim("ada", 0.0)]);
        assert!(
            board
                .step(&[loom("loom", 8, 0.0)], everyone, &[finish("ada", &old)])
                .is_empty()
        );
        board.step(&[loom("loom", 8, 0.0)], everyone, &[claim("bo", 0.0)]);
        // The holder leaves the world: the one waiting gets it.
        let without_ada = |id: &str| (id != "ada").then_some((1, [0.0; 3]));
        board.step(&[loom("loom", 8, 0.0)], without_ada, &[]);
        assert_eq!(board.held("bo"), Some("loom"));
        board.step(&[], everyone, &[]);
        assert_eq!(board.held("bo"), None);
    }

    #[test]
    fn spots_are_shared_out_nearest_first_and_waiting_runs_out() {
        let looms = [loom("a", 1, 9.0), loom("b", 1, 1.0), loom("c", 1, 1.0)];
        let mut board = Board::default();
        board.step(&looms, everyone, &[claim("x", 0.0), claim("y", 0.0)]);
        assert_eq!((board.held("x"), board.held("y")), (Some("b"), Some("c")));
        let brief = |wait| Order::Claim {
            worker: "z".into(),
            job: "kiln".into(),
            priority: 0.0,
            wait,
        };
        board.step(&looms, everyone, &[brief(0)]);
        assert!(!sense(&board).workers["z"].waiting);
        board.step(&looms, everyone, &[brief(2)]);
        assert!(sense(&board).workers["z"].waiting);
        board.step(&looms, everyone, &[]);
        board.step(&looms, everyone, &[]);
        assert!(!sense(&board).workers["z"].waiting);
        // A closed spot takes nobody new.
        let mut shut = [loom("a", 1, 9.0)];
        shut[0].closed = true;
        let mut board = Board::default();
        board.step(&shut, everyone, &[claim("x", 0.0)]);
        assert_eq!(board.held("x"), None);
    }
}
