//! What is due next. Three ways to keep the same list: they hand events out
//! in the same order and differ only in what that costs, so any of them can
//! run any world.

use super::state::Key;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// One thing on the calendar: when, which timer, wait or event slot, and
/// which use of that slot. An entry whose slot moved on is stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Due {
    pub key: Key,
    pub slot: u32,
    pub gen_: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Strategy {
    /// A binary heap.
    Heap,
    /// A ring of the next ticks, with a heap for everything later.
    #[default]
    Wheel,
    /// A plain list, looked through each time.
    Scan,
}

#[derive(Debug, Clone)]
pub enum Calendar {
    Heap(BinaryHeap<Reverse<Due>>),
    Wheel(Box<Wheel>),
    Scan(Vec<Due>),
}

impl Calendar {
    pub fn new(strategy: Strategy, now: i64) -> Self {
        match strategy {
            Strategy::Heap => Calendar::Heap(BinaryHeap::new()),
            Strategy::Wheel => Calendar::Wheel(Box::new(Wheel::new(now))),
            Strategy::Scan => Calendar::Scan(Vec::new()),
        }
    }

    pub fn push(&mut self, due: Due) {
        match self {
            Calendar::Heap(heap) => heap.push(Reverse(due)),
            Calendar::Wheel(wheel) => wheel.push(due),
            Calendar::Scan(list) => list.push(due),
        }
    }

    /// The first thing due by the end of `tick`.
    pub fn pop(&mut self, tick: i64) -> Option<Due> {
        match self {
            Calendar::Heap(heap) => {
                if heap.peek()?.0.key.tick > tick {
                    return None;
                }
                heap.pop().map(|due| due.0)
            }
            Calendar::Wheel(wheel) => wheel.pop(tick),
            Calendar::Scan(list) => {
                let at = (0..list.len())
                    .filter(|i| list[*i].key.tick <= tick)
                    .min_by_key(|i| list[*i])?;
                Some(list.swap_remove(at))
            }
        }
    }

    /// Whether anything is due by the end of `tick`.
    pub fn waits(&mut self, tick: i64) -> bool {
        let due = self.pop(tick);
        if let Some(due) = due {
            self.push(due);
        }
        due.is_some()
    }

    pub fn len(&self) -> usize {
        match self {
            Calendar::Heap(heap) => heap.len(),
            Calendar::Wheel(wheel) => wheel.count,
            Calendar::Scan(list) => list.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn bytes(&self) -> usize {
        size_of::<Due>()
            * match self {
                Calendar::Heap(heap) => heap.capacity(),
                Calendar::Wheel(wheel) => {
                    wheel.today.capacity()
                        + wheel.late.capacity()
                        + wheel.far.capacity()
                        + wheel.spare.iter().map(Vec::capacity).sum::<usize>()
                        + wheel.ring.iter().map(Vec::capacity).sum::<usize>()
                }
                Calendar::Scan(list) => list.capacity(),
            }
    }
}

const RING: usize = 1024;
const SPARE: usize = 4;

/// The next [`RING`] ticks each have a list, sorted when its tick comes.
#[derive(Debug, Clone)]
pub struct Wheel {
    /// The tick being handed out.
    now: i64,
    ring: Vec<Vec<Due>>,
    /// Which lists hold anything.
    used: [u64; RING / 64],
    /// What is left of `now`, last first.
    today: Vec<Due>,
    /// Added to `now` after it was sorted.
    late: BinaryHeap<Reverse<Due>>,
    far: BinaryHeap<Reverse<Due>>,
    count: usize,
    /// Emptied lists to use again, so room is only kept where it's needed.
    spare: Vec<Vec<Due>>,
}

impl Wheel {
    fn new(now: i64) -> Self {
        Self {
            now,
            ring: vec![Vec::new(); RING],
            used: [0; RING / 64],
            today: Vec::new(),
            late: BinaryHeap::new(),
            far: BinaryHeap::new(),
            count: 0,
            spare: Vec::new(),
        }
    }

    fn push(&mut self, due: Due) {
        self.count += 1;
        self.file(due);
    }

    fn file(&mut self, due: Due) {
        let tick = due.key.tick;
        if tick <= self.now {
            self.late.push(Reverse(due));
        } else if tick - self.now < RING as i64 {
            let at = (tick as usize) % RING;
            if self.used[at / 64] >> (at % 64) & 1 == 0 {
                self.ring[at] = self.spare.pop().unwrap_or_default();
            }
            self.ring[at].push(due);
            self.used[at / 64] |= 1 << (at % 64);
        } else {
            self.far.push(Reverse(due));
        }
    }

    /// The next tick after `now` with something in the ring.
    fn next_in_ring(&self) -> Option<i64> {
        let start = (self.now as usize + 1) % RING;
        let mut word = start / 64;
        let mut bits = self.used[word] & (!0 << (start % 64));
        for step in 0..=RING / 64 {
            if bits != 0 {
                let at = word * 64 + bits.trailing_zeros() as usize;
                let ahead = (at + RING - start) % RING;
                return Some(self.now + 1 + ahead as i64);
            }
            word = (word + 1) % (RING / 64);
            bits = self.used[word];
            if step + 1 == RING / 64 {
                // Back at the first word: only what came before the start.
                bits &= !(!0 << (start % 64));
            }
        }
        None
    }

    fn pop(&mut self, tick: i64) -> Option<Due> {
        loop {
            // A shorter run than the last one may ask for less than it got to.
            let first = match (self.today.last(), self.late.peek()) {
                (Some(a), Some(Reverse(b))) => Some(a.min(b)),
                (a, b) => a.or(b.map(|due| &due.0)),
            };
            if first.is_some_and(|due| due.key.tick > tick) {
                return None;
            }
            let due = match (self.today.last(), self.late.peek()) {
                (Some(a), Some(Reverse(b))) if b < a => self.late.pop().map(|due| due.0),
                (Some(_), _) => self.today.pop(),
                (None, Some(_)) => self.late.pop().map(|due| due.0),
                (None, None) => None,
            };
            if due.is_some() {
                self.count -= 1;
                return due;
            }
            let ring = self.next_in_ring();
            let far = self.far.peek().map(|due| due.0.key.tick);
            let next = match (ring, far) {
                (Some(a), Some(b)) => a.min(b),
                (a, b) => a.or(b)?,
            };
            if next > tick {
                return None;
            }
            self.now = next;
            while self
                .far
                .peek()
                .is_some_and(|due| due.0.key.tick - next < RING as i64)
            {
                let due = self.far.pop().expect("peeked").0;
                self.file(due);
            }
            let at = (next as usize) % RING;
            if self.used[at / 64] >> (at % 64) & 1 == 1 {
                self.used[at / 64] &= !(1 << (at % 64));
                let done = std::mem::replace(&mut self.today, std::mem::take(&mut self.ring[at]));
                if self.spare.len() < SPARE {
                    self.spare.push(done);
                }
                self.today.sort_unstable_by(|a, b| b.cmp(a));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::rng::Dice;
    use super::super::spec::Phase;
    use super::*;

    fn due(tick: i64, round: u32, number: u64) -> Due {
        Due {
            key: Key {
                tick,
                round,
                phase: Phase::Make,
                region: 0,
                class: 2,
                from: 0,
                number,
            },
            slot: number as u32,
            gen_: 0,
        }
    }

    /// Every way hands out the same events in the same order while more
    /// keep coming, near, far and in the tick being handed out.
    #[test]
    fn every_way_keeps_the_same_order() {
        for seed in 0..40 {
            let run = |strategy| {
                let mut dice = Dice::new(seed, &[]);
                let mut calendar = Calendar::new(strategy, 0);
                let mut number = 0;
                let mut add = |calendar: &mut Calendar, tick, round| {
                    number += 1;
                    calendar.push(due(tick, round, number));
                };
                for _ in 0..200 {
                    add(&mut calendar, 1 + dice.below(5000) as i64, 0);
                }
                let (mut out, mut until) = (Vec::new(), 0);
                while !calendar.is_empty() && out.len() < 3000 {
                    until += dice.below(700) as i64;
                    while let Some(next) = calendar.pop(until) {
                        out.push(next);
                        assert!(next.key.tick <= until);
                        let now = next.key;
                        match dice.below(6) {
                            0 => add(&mut calendar, now.tick, now.round + 1),
                            1 => add(&mut calendar, now.tick + 1, 0),
                            2 => add(&mut calendar, now.tick + 1023, 0),
                            3 => add(&mut calendar, now.tick + 1024, 0),
                            4 if out.len() % 3 == 0 => {
                                add(&mut calendar, now.tick + dice.below(9000) as i64 + 1, 0)
                            }
                            _ => {}
                        }
                        if out.len() >= 3000 {
                            break;
                        }
                    }
                }
                assert!(out.windows(2).all(|w| w[0] < w[1]), "{strategy:?}");
                (out, calendar.len())
            };
            let heap = run(Strategy::Heap);
            assert_eq!(heap, run(Strategy::Wheel), "seed {seed}");
            assert_eq!(heap, run(Strategy::Scan), "seed {seed}");
        }
    }
}
