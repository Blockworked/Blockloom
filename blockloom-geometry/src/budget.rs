//! What is in memory, in bytes, and what each model shows of it.
//!
//! A page goes from nowhere to being read, unpacked, sent to the GPU, ready,
//! and on its way out. Its bytes are set aside before it is asked for and
//! given back once nothing can still be using them, so the totals here are
//! what is really held at any moment and not what ought to be.
//!
//! Each model keeps a legal cut (see [`crate::cut`]). Showing more detail
//! waits for the whole page of a group. Showing less never waits: the page of
//! every group above an open one stays in memory for as long as it is open.
//!
//! There is no clock, file or GPU in here. The player tells it what happened
//! and does what it says, and the tests do the same with worse luck.

use crate::cut::{Cut, Graph, GroupRow};
use crate::pack::{COARSEST, Head};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::Arc;

/// What may be held, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    /// Triangles on the GPU: ready, arriving and leaving.
    pub gpu: u64,
    /// Everything on the way there, and the tables of groups and clusters.
    pub cpu: u64,
    /// Sent to the GPU in one frame.
    pub upload: u64,
    /// Pages being read at once.
    pub reads: usize,
    /// How many pixels an error may show before detail is wanted.
    pub pixels: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            gpu: 256 << 20,
            cpu: 96 << 20,
            upload: 4 << 20,
            reads: 16,
            pixels: 1.0,
        }
    }
}

/// Detail once shown stays until its error is down to this share of what
/// brought it in, so that standing still at the edge doesn't flicker.
const KEEP: f32 = 0.6;
/// Something already loaded counts for this much more than something not.
const HELD: f32 = 1.3;
/// The share of the GPU's bytes a plan may fill. The rest is for pages on
/// their way in while others are on their way out.
const PLAN: f64 = 0.9;
/// Spare pages stay for as long as no more than this share is taken. Past it
/// there are gaps in between, but seldom a place side by side.
const EASY: f64 = 0.95;
/// How much less a plan may fill each time the GPU had no place for a page,
/// and how much of what leaves is added to it again.
const TIGHTER: f64 = 0.04;
const LOOSER: f64 = 0.25;
/// An error is never said to be more pixels than this.
pub const MOST_PIXELS: f32 = 99_999.0;
/// Frames before a page that failed is asked for again, doubled each time.
const AGAIN: u64 = 30;
/// Frames until the places of spare pages that had to go are free.
const SOON: u64 = 4;
/// Times a page may fail before it is given up on.
const TRIES: u32 = 4;
/// Frames a new bake of a model may take to catch up with the old one's
/// detail before it is shown with less.
const CATCH_UP: u64 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PackKey(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ModelKey(pub u32);

/// One page in memory. Never used for a different page later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PageKey(pub u64);

/// How much a group's detail is wanted.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Want {
    /// How many pixels the coarse side can be off by, at most.
    pub pixels: f32,
    /// What goes first when there isn't room for everything.
    pub rank: f32,
}

/// A page to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read {
    pub key: PageKey,
    pub pack: PackKey,
    pub page: u32,
}

/// A change to what a model shows. Each one swaps a piece of its surface for
/// the same piece, and they are in an order that can be followed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Show `pack` at its coarsest and nothing else.
    Start { model: ModelKey, pack: PackKey },
    /// Show the fine side of a group in place of its coarse side.
    Open { model: ModelKey, group: u32 },
    /// The other way round.
    Close { model: ModelKey, group: u32 },
}

/// Why a piece isn't shown finer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Coarse {
    /// It is as fine as the model gets.
    Finest,
    /// The error is under the limit.
    Enough,
    /// More would not fit in the memory set aside.
    Budget,
    /// It is being read or sent.
    Loading,
    /// It is waiting for a turn to be read.
    Queued,
    /// Its page can't be read.
    Broken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Asked for. `dropped` once nobody wants it, though its bytes stay until
    /// the reader is done with them.
    Reading {
        dropped: bool,
    },
    Unpacked,
    /// With the renderer, not yet known to be drawable.
    Sent,
    Ready,
    /// Given up at a frame. Its bytes stay until the GPU is done with that
    /// frame.
    Leaving {
        frame: u64,
    },
}

/// What a page takes, by what it is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Size {
    gpu: u64,
    /// As stored and unpacked.
    read: u64,
}

impl Size {
    /// The most of the computer's memory it takes on its way: as stored with
    /// room to unpack it, or unpacked with a copy to send.
    fn path(&self) -> u64 {
        (self.read + self.gpu).max(2 * self.gpu)
    }
}

struct Page {
    /// What is in it: pages with the same contents are one page.
    name: [u8; 32],
    state: State,
    size: Size,
    /// Open groups and packs that need it.
    leases: u32,
    /// Where it is read from.
    from: (PackKey, u32),
    /// The reader has been told, and will answer.
    asked: bool,
    /// Its copy on the way to the GPU is let go after this frame is done.
    copy: Option<u64>,
    /// The last frame some plan had a use for it.
    wanted: u64,
}

#[derive(Clone, Copy, Debug)]
struct Failure {
    tries: u32,
    until: u64,
}

struct Pack {
    head: Arc<Head>,
    names: Vec<[u8; 32]>,
    sizes: Vec<Size>,
    /// Groups under each group, each once.
    below: Vec<Vec<u32>>,
    failed: HashMap<u32, Failure>,
    models: u32,
    memory: u64,
}

/// A model showing one pack.
struct Shown {
    pack: PackKey,
    cut: Cut,
}

struct Model {
    shown: Option<Shown>,
    /// A newer pack getting ready behind the one on show.
    next: Option<(Shown, u64)>,
    wanted: PackKey,
}

/// Every byte held, by where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    /// Tables of groups and clusters.
    pub heads: u64,
    /// Files being read and unpacked.
    pub reading: u64,
    /// Unpacked and waiting, or being copied out.
    pub waiting: u64,
    /// Copies on their way to the GPU.
    pub copies: u64,
    /// On the GPU and drawable.
    pub ready: u64,
    /// Room on the GPU for what is on its way.
    pub arriving: u64,
    /// On the GPU, let go, and maybe still being drawn.
    pub leaving: u64,
}

impl Ledger {
    pub fn cpu(&self) -> u64 {
        self.heads + self.reading + self.waiting + self.copies
    }

    pub fn gpu(&self) -> u64 {
        self.ready + self.arriving + self.leaving
    }
}

/// Totals since the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    pub peak_gpu: u64,
    pub peak_cpu: u64,
    pub read: u64,
    pub sent: u64,
    pub pages_in: u64,
    pub pages_out: u64,
    pub cancelled: u64,
    pub failed: u64,
    /// Pages the GPU had no place for.
    pub refused: u64,
    /// Answers that came for a page nobody was waiting for any more.
    pub stale: u64,
    pub opened: u64,
    pub closed: u64,
    /// Frames where something wanted was not on show yet.
    pub behind: u64,
    /// Frames where the memory set aside was why.
    pub squeezed: u64,
}

/// What the last plan came to, for one model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Standing {
    /// Groups wanted open, of those that fit.
    pub wanted: u32,
    pub open: u32,
    /// Groups left closed for want of memory.
    pub squeezed: u32,
    /// The worst error on show, in pixels.
    pub worst: f32,
}

#[derive(Default)]
pub struct Keeper {
    limits: Limits,
    packs: HashMap<PackKey, Pack>,
    models: HashMap<ModelKey, Model>,
    pages: HashMap<PageKey, Page>,
    by_name: HashMap<[u8; 32], PageKey>,
    next: u64,
    frame: u64,
    done: u64,
    reads: Vec<Read>,
    frees: Vec<PageKey>,
    changes: Vec<Change>,
    ledger: Ledger,
    totals: Totals,
    standing: HashMap<ModelKey, Standing>,
    /// How much less than its share a plan may fill. Goes up when the GPU has
    /// the bytes but not in one piece, and comes down as pages leave: until
    /// then there are the same gaps, and asking again changes nothing.
    tight: f64,
    /// No page is asked for before this frame.
    hold: u64,
    /// The GPU had no place for a page since the last plan.
    full: bool,
    /// Groups the last plan chose, and what it left out.
    chosen: HashMap<ModelKey, Vec<Pick>>,
    /// The chosen groups in the order they were picked.
    order: Vec<(PackKey, u32)>,
}

/// What a plan made of a group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Pick {
    /// Its error is small enough, or it was never reached.
    #[default]
    Enough,
    Chosen,
    NoRoom,
    Broken,
}

struct Entry {
    rank: f32,
    model: ModelKey,
    next: bool,
    group: u32,
}

impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Entry {}

impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.rank
            .total_cmp(&other.rank)
            .then(other.model.cmp(&self.model))
            .then(self.next.cmp(&other.next))
            .then(self.group.cmp(&other.group))
    }
}

impl Keeper {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// New limits. What is over them goes as the next plans are made.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    pub fn ledger(&self) -> Ledger {
        self.ledger
    }

    pub fn totals(&self) -> Totals {
        self.totals
    }

    pub fn standing(&self, model: ModelKey) -> Standing {
        self.standing.get(&model).copied().unwrap_or_default()
    }

    pub fn head(&self, pack: PackKey) -> Option<&Arc<Head>> {
        self.packs.get(&pack).map(|p| &p.head)
    }

    /// The pack a model shows, and how it is cut.
    pub fn shown(&self, model: ModelKey) -> Option<(PackKey, &Cut)> {
        let shown = self.models.get(&model)?.shown.as_ref()?;
        Some((shown.pack, &shown.cut))
    }

    /// The page in memory that holds `page` of `pack`, if it can be drawn.
    pub fn ready(&self, pack: PackKey, page: u32) -> Option<PageKey> {
        let name = self.packs.get(&pack)?.names.get(page as usize)?;
        let key = *self.by_name.get(name)?;
        (self.pages[&key].state == State::Ready).then_some(key)
    }

    // --- Packs and models -------------------------------------------------

    /// Takes in a pack, or says why there is no room for even its coarsest
    /// level. A pack that isn't taken in is drawn the ordinary way.
    pub fn add_pack(&mut self, head: Arc<Head>) -> Result<PackKey, String> {
        let sizes = sizes_of(&head);
        let memory = tables(&head);
        self.room_for(Some((&sizes, memory)))?;
        let names = (0..head.pages.len() as u32)
            .map(|page| name_of(&head, page))
            .collect();
        let mut below = vec![Vec::new(); head.graph.groups.len()];
        for g in 0..head.graph.groups.len() as u32 {
            for &above in head.graph.above_of(g) {
                below[above as usize].push(g);
            }
        }
        let key = PackKey(self.fresh() as u32);
        self.ledger.heads += memory;
        self.packs.insert(
            key,
            Pack {
                head,
                names,
                sizes,
                below,
                failed: HashMap::new(),
                models: 0,
                memory,
            },
        );
        self.peak();
        Ok(key)
    }

    /// Whether the limits still hold what every pack here can't do without.
    /// They may have been lowered since.
    pub fn enough(&self) -> Result<(), String> {
        self.room_for(None)
    }

    /// The coarsest level of everything, and the biggest page on its way.
    fn room_for(&self, new: Option<(&[Size], u64)>) -> Result<(), String> {
        let tables = self.ledger.heads + new.map_or(0, |(_, memory)| memory);
        let all = || (self.packs.values().map(|p| &p.sizes[..])).chain(new.map(|(s, _)| s));
        need(all, tables).fit(&self.limits)
    }

    /// Stands a model of `pack`.
    pub fn add_model(&mut self, pack: PackKey) -> ModelKey {
        let key = ModelKey(self.fresh() as u32);
        self.models.insert(
            key,
            Model {
                shown: None,
                next: None,
                wanted: pack,
            },
        );
        if let Some(pack) = self.packs.get_mut(&pack) {
            pack.models += 1;
        }
        key
    }

    /// Changes a model to a newer bake. The old one stays on show until the
    /// new one can show as much.
    pub fn change_pack(&mut self, model: ModelKey, pack: PackKey) {
        let Some(entry) = self.models.get_mut(&model) else {
            return;
        };
        if entry.wanted == pack {
            return;
        }
        let old = std::mem::replace(&mut entry.wanted, pack);
        let shows = entry.shown.as_ref().map(|s| s.pack);
        if let Some((next, _)) = entry.next.take() {
            self.let_go(&next);
        }
        // A model counts once for the pack it shows and once for the one it
        // is waiting for.
        if shows != Some(pack)
            && let Some(pack) = self.packs.get_mut(&pack)
        {
            pack.models += 1;
        }
        if shows != Some(old) {
            self.leave_pack(old);
        }
    }

    pub fn remove_model(&mut self, model: ModelKey) {
        let Some(entry) = self.models.remove(&model) else {
            return;
        };
        self.standing.remove(&model);
        self.chosen.remove(&model);
        let mut packs = vec![entry.wanted];
        if let Some(shown) = &entry.shown {
            self.let_go(shown);
            packs.push(shown.pack);
        }
        if let Some((next, _)) = &entry.next {
            self.let_go(next);
        }
        packs.sort_unstable();
        packs.dedup();
        for pack in packs {
            self.leave_pack(pack);
        }
    }

    /// Takes away every model that shows a pack or waits for it, and with the
    /// last of them the pack.
    pub fn close_pack(&mut self, pack: PackKey) {
        let models: Vec<ModelKey> = (self.models.iter())
            .filter(|(_, e)| e.wanted == pack || e.shown.as_ref().is_some_and(|s| s.pack == pack))
            .map(|(&key, _)| key)
            .collect();
        for key in models {
            self.remove_model(key);
        }
        if self.packs.get(&pack).is_some_and(|p| p.models == 0) {
            self.leave_pack(pack);
        }
    }

    /// Whether a model shows one pack while another gets ready.
    pub fn changing(&self, model: ModelKey) -> bool {
        (self.models.get(&model))
            .is_some_and(|e| e.shown.as_ref().is_some_and(|s| s.pack != e.wanted))
    }

    pub fn knows(&self, model: ModelKey) -> bool {
        self.models.contains_key(&model)
    }

    fn leave_pack(&mut self, key: PackKey) {
        let Some(pack) = self.packs.get_mut(&key) else {
            return;
        };
        pack.models = pack.models.saturating_sub(1);
        if pack.models == 0 {
            let pack = self.packs.remove(&key).expect("it was there");
            self.ledger.heads -= pack.memory;
            self.move_reads(key);
        }
    }

    /// Reads from a pack that went, which nobody has been asked for yet: the
    /// same page in another pack will do, and the rest come off the books.
    fn move_reads(&mut self, gone: PackKey) {
        let mut kept = Vec::with_capacity(self.reads.len());
        for mut read in std::mem::take(&mut self.reads) {
            if read.pack == gone {
                let name = self.pages.get(&read.key).map(|page| page.name);
                let other = (self.packs.iter())
                    .filter_map(|(&key, pack)| {
                        let page = pack.names.iter().position(|n| Some(*n) == name)?;
                        Some((key, page as u32))
                    })
                    .min();
                let Some(from) = other else {
                    self.totals.cancelled += 1;
                    self.forget(read.key);
                    continue;
                };
                (read.pack, read.page) = from;
                self.pages.get_mut(&read.key).expect("just seen").from = from;
            }
            kept.push(read);
        }
        self.reads = kept;
    }

    /// Gives back every page a cut was using.
    fn let_go(&mut self, shown: &Shown) {
        self.lease(shown.pack, COARSEST, -1);
        for group in shown.cut.opened().collect::<Vec<_>>() {
            self.lease(shown.pack, group + 1, -1);
        }
    }

    fn lease(&mut self, pack: PackKey, page: u32, by: i32) {
        let key = self
            .packs
            .get(&pack)
            .and_then(|p| self.by_name.get(&p.names[page as usize]))
            .and_then(|key| self.pages.get_mut(key));
        if let Some(page) = key {
            page.leases = page.leases.checked_add_signed(by).expect("leases add up");
        }
    }

    fn fresh(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    // --- One frame --------------------------------------------------------

    /// Works out what every model should show, from how much `want` says each
    /// group matters, and takes the steps that can be taken now.
    pub fn plan(&mut self, want: &dyn Fn(ModelKey, &Head, u32) -> Want) {
        self.frame += 1;
        self.settle();
        self.choose(want);
        self.mark_wanted();
        self.cancel();
        self.close();
        self.shed();
        self.request();
        self.open();
        self.swap();
        self.judge(want);
        self.peak();
    }

    /// Picks the groups to have open: the ones whose error shows most first,
    /// for as long as their pages fit.
    fn choose(&mut self, want: &dyn Fn(ModelKey, &Head, u32) -> Want) {
        self.chosen.clear();
        self.standing.clear();
        self.order.clear();
        let share = PLAN * (1.0 - self.tight);
        let room = (self.limits.gpu as f64 * share) as u64;
        let mut counted: HashSet<[u8; 32]> = HashSet::new();
        let mut used = 0;
        let mut heap = BinaryHeap::new();
        let mut waits: HashMap<(ModelKey, bool), Vec<u8>> = HashMap::new();
        let mut picks: HashMap<(ModelKey, bool), Vec<Pick>> = HashMap::new();
        let mut keys: Vec<ModelKey> = self.models.keys().copied().collect();
        keys.sort_unstable();
        // A model about to change packs, where the new one gets half the room:
        // what it has when it takes over is all there is to see.
        let changing: HashSet<ModelKey> = (self.models.iter())
            .filter(|(_, e)| e.shown.as_ref().is_some_and(|s| s.pack != e.wanted))
            .map(|(&key, _)| key)
            .collect();
        let weigh =
            |this: &Self, shown: Option<&Shown>, pack: &Pack, model, next: bool, group: u32| {
                let want = want(model, &pack.head, group);
                let open = shown.is_some_and(|s| s.cut.is_open(group));
                let limit = this.limits.pixels * if open { KEEP } else { 1.0 };
                (want.pixels > limit).then(|| {
                    let here = this
                        .by_name
                        .get(&pack.names[group as usize + 1])
                        .is_some_and(|key| !matches!(this.pages[key].state, State::Leaving { .. }));
                    let held = here && (next || !changing.contains(&model));
                    want.rank * if held { HELD } else { 1.0 }
                })
            };
        // A model showing one pack while another gets ready plans for both.
        let sides: Vec<(ModelKey, bool, PackKey)> = keys
            .iter()
            .flat_map(|&model| {
                let entry = &self.models[&model];
                let shown = entry.shown.as_ref().map(|s| (model, false, s.pack));
                let next = (shown.is_none_or(|(.., pack)| pack != entry.wanted)).then_some((
                    model,
                    true,
                    entry.wanted,
                ));
                shown.into_iter().chain(next)
            })
            .collect();
        for &(model, next, key) in &sides {
            let Some(pack) = self.packs.get(&key) else {
                continue;
            };
            if counted.insert(pack.names[0]) {
                used += pack.sizes[0].gpu;
            }
            let graph = &pack.head.graph;
            let count = graph.groups.len();
            picks.insert((model, next), vec![Pick::Enough; count]);
            waits.insert(
                (model, next),
                (0..count as u32)
                    .map(|g| graph.above_of(g).len().min(255) as u8)
                    .collect(),
            );
            let shown = self.side(model, next);
            for g in (0..count as u32).filter(|&g| graph.above_of(g).is_empty()) {
                if let Some(rank) = weigh(self, shown, pack, model, next, g) {
                    heap.push(Entry {
                        rank,
                        model,
                        next,
                        group: g,
                    });
                }
            }
        }
        while let Some(Entry {
            model, next, group, ..
        }) = heap.pop()
        {
            let entry = &self.models[&model];
            let key = match (&entry.shown, next) {
                (Some(shown), false) => shown.pack,
                _ => entry.wanted,
            };
            let pack = &self.packs[&key];
            let pick = &mut picks.get_mut(&(model, next)).expect("it was added")[group as usize];
            let page = group as usize + 1;
            if pack
                .failed
                .get(&(page as u32))
                .is_some_and(|f| f.tries >= TRIES)
            {
                *pick = Pick::Broken;
                continue;
            }
            if !counted.contains(&pack.names[page]) {
                let size = pack.sizes[page].gpu;
                if used + size > room {
                    *pick = Pick::NoRoom;
                    continue;
                }
                used += size;
                counted.insert(pack.names[page]);
            }
            *pick = Pick::Chosen;
            self.order.push((key, group));
            let shown = self.side(model, next);
            let waits = waits.get_mut(&(model, next)).expect("it was added");
            for &under in &pack.below[group as usize] {
                let wait = &mut waits[under as usize];
                *wait -= 1;
                if *wait == 0
                    && let Some(rank) = weigh(self, shown, pack, model, next, under)
                {
                    heap.push(Entry {
                        rank,
                        model,
                        next,
                        group: under,
                    });
                }
            }
        }
        for (model, next, _) in sides {
            let Some(list) = picks.remove(&(model, next)) else {
                continue;
            };
            if next {
                self.chosen.insert(ModelKey(model.0 | NEXT), list);
            } else {
                self.standing.insert(model, tally(&list));
                self.chosen.insert(model, list);
            }
        }
    }

    fn side(&self, model: ModelKey, next: bool) -> Option<&Shown> {
        let entry = &self.models[&model];
        match next {
            false => entry.shown.as_ref(),
            true => entry.next.as_ref().map(|(shown, _)| shown),
        }
    }

    /// Every page some plan chose, and the coarsest ones.
    fn mark_wanted(&mut self) {
        let frame = self.frame;
        let mut names: Vec<[u8; 32]> = Vec::new();
        for (model, next, pack) in self.sides() {
            let pack = &self.packs[&pack];
            names.push(pack.names[0]);
            if let Some(list) = self.chosen.get(&plan_key(model, next)) {
                names.extend(
                    (list.iter().enumerate())
                        .filter(|(_, pick)| **pick == Pick::Chosen)
                        .map(|(g, _)| pack.names[g + 1]),
                );
            }
        }
        for name in names {
            if let Some(page) = self.by_name.get(&name).and_then(|k| self.pages.get_mut(k)) {
                page.wanted = frame;
            }
        }
    }

    /// Each model's packs: the one on show, and one getting ready.
    fn sides(&self) -> Vec<(ModelKey, bool, PackKey)> {
        let mut out = Vec::new();
        for (&model, entry) in &self.models {
            if let Some(shown) = &entry.shown {
                out.push((model, false, shown.pack));
            }
            if entry.shown.as_ref().is_none_or(|s| s.pack != entry.wanted) {
                out.push((model, true, entry.wanted));
            }
        }
        out.retain(|(.., pack)| self.packs.contains_key(pack));
        out.sort_unstable();
        out
    }

    /// Lets go of pages on their way that no plan wants any more.
    fn cancel(&mut self) {
        let mut gone = Vec::new();
        for (&key, page) in &mut self.pages {
            let unwanted = page.wanted != self.frame && page.leases == 0;
            match &mut page.state {
                State::Reading { dropped } => {
                    if unwanted && !*dropped {
                        *dropped = true;
                        self.totals.cancelled += 1;
                    } else if !unwanted {
                        *dropped = false;
                    }
                }
                State::Unpacked if unwanted => gone.push(key),
                _ => {}
            }
        }
        for key in gone {
            self.totals.cancelled += 1;
            self.frees.push(key);
            self.forget(key);
        }
    }

    /// Takes a page that never reached the GPU off the books.
    fn forget(&mut self, key: PageKey) {
        let Some(page) = self.pages.remove(&key) else {
            return;
        };
        self.by_name.remove(&page.name);
        self.ledger.arriving -= page.size.gpu;
        match page.state {
            State::Reading { .. } => self.ledger.reading -= page.size.read + page.size.gpu,
            State::Unpacked => self.ledger.waiting -= page.size.gpu,
            _ => unreachable!("it is on the GPU"),
        }
    }

    /// Goes back to less detail where the plan says so, deepest first.
    fn close(&mut self) {
        for (model, next, pack) in self.sides() {
            let Some(list) = self.chosen.get(&plan_key(model, next)) else {
                continue;
            };
            let Some(shown) = self.side(model, next) else {
                continue;
            };
            let groups: Vec<u32> = shown
                .cut
                .opened()
                .filter(|&g| list[g as usize] != Pick::Chosen)
                .collect();
            let head = self.packs[&pack].head.clone();
            for group in groups {
                let entry = self.models.get_mut(&model).expect("it is there");
                let side = match next {
                    false => entry.shown.as_mut(),
                    true => entry.next.as_mut().map(|(s, _)| s),
                };
                if side.is_some_and(|s| s.cut.close(&head.graph, group)) {
                    self.lease(pack, group + 1, -1);
                    if !next {
                        self.totals.closed += 1;
                        self.changes.push(Change::Close { model, group });
                    }
                }
            }
        }
    }

    /// Asks for chosen pages that aren't here, making room for them.
    fn request(&mut self) {
        if self.frame < self.hold {
            return;
        }
        let absent = |this: &Self, key: PackKey, page: u32| {
            !this
                .by_name
                .contains_key(&this.packs[&key].names[page as usize])
        };
        let mut missing: Vec<(PackKey, u32)> = (self.sides().into_iter())
            .map(|(.., key)| (key, COARSEST))
            .filter(|&(key, page)| absent(self, key, page))
            .collect();
        missing.extend(
            self.order
                .iter()
                .map(|&(key, group)| (key, group + 1))
                .filter(|&(key, page)| absent(self, key, page)),
        );
        let mut busy = self
            .pages
            .values()
            .filter(|p| matches!(p.state, State::Reading { .. }))
            .count();
        for (key, page) in missing {
            if busy >= self.limits.reads {
                break;
            }
            let pack = &self.packs[&key];
            let name = pack.names[page as usize];
            let waiting = pack
                .failed
                .get(&page)
                .is_some_and(|f| f.until > self.frame || (f.tries >= TRIES && page != COARSEST));
            if waiting || self.by_name.contains_key(&name) {
                continue;
            }
            let size = pack.sizes[page as usize];
            if !self.make_room(size) {
                // What matters most waits for its bytes, and nothing smaller
                // jumps ahead to take them.
                break;
            }
            let id = PageKey(self.fresh());
            self.ledger.arriving += size.gpu;
            self.ledger.reading += size.read + size.gpu;
            self.pages.insert(
                id,
                Page {
                    name,
                    state: State::Reading { dropped: false },
                    size,
                    leases: 0,
                    from: (key, page),
                    asked: false,
                    copy: None,
                    wanted: self.frame,
                },
            );
            self.by_name.insert(name, id);
            self.reads.push(Read {
                key: id,
                pack: key,
                page,
            });
            busy += 1;
        }
    }

    /// Lets spare pages go for as long as more is held than may be, as after
    /// the limit was lowered. All of them go when no model is left.
    fn shed(&mut self) {
        let full = std::mem::take(&mut self.full);
        if self.models.is_empty() || full {
            // Spare pages may be all that is in the way. If there are none,
            // what the plan chose doesn't go in side by side, and it has to
            // choose less.
            if self.evict_some(u64::MAX) {
                self.hold = self.hold.min(self.frame + SOON);
            } else if full {
                self.tight = (self.tight + TIGHTER).min(0.5);
            }
            return;
        }
        let over = (self.ledger.gpu() - self.ledger.leaving).saturating_sub(self.limits.gpu);
        self.evict_some(over);
    }

    /// Whether `size` fits now. When it doesn't, starts what will make it fit.
    fn make_room(&mut self, size: Size) -> bool {
        if self.to_come() + size.path() > self.limits.cpu {
            return false;
        }
        // What is leaving already will make room without any help.
        let easy = (self.limits.gpu as f64 * EASY) as u64;
        let need = (self.ledger.gpu() + size.gpu).saturating_sub(easy);
        self.evict_some(need.saturating_sub(self.ledger.leaving));
        self.ledger.gpu() + size.gpu <= self.limits.gpu
    }

    /// The most the computer's memory can come to without asking for anything
    /// else. A page on its way grows: a copy of it is made to send.
    fn to_come(&self) -> u64 {
        let pages = self.pages.values().map(|page| match page.state {
            State::Reading { .. } => page.size.path(),
            State::Unpacked | State::Sent => 2 * page.size.gpu,
            _ if page.copy.is_some() => page.size.gpu,
            _ => 0,
        });
        self.ledger.heads + pages.sum::<u64>()
    }

    /// Spare pages worth `need` bytes go, the longest unwanted first.
    /// False if there were none.
    fn evict_some(&mut self, mut need: u64) -> bool {
        if need == 0 {
            return false;
        }
        let mut spare: Vec<(u64, PageKey, u64)> = self
            .pages
            .iter()
            .filter(|(_, p)| {
                p.leases == 0 && p.wanted != self.frame && matches!(p.state, State::Ready)
            })
            .map(|(&key, p)| (p.wanted, key, p.size.gpu))
            .collect();
        spare.sort_unstable();
        let any = !spare.is_empty();
        for (_, key, bytes) in spare {
            if need == 0 {
                break;
            }
            self.evict(key);
            need = need.saturating_sub(bytes);
        }
        any
    }

    fn evict(&mut self, key: PageKey) {
        let Some(page) = self.pages.get_mut(&key) else {
            return;
        };
        debug_assert!(page.leases == 0 && page.state == State::Ready);
        page.state = State::Leaving { frame: self.frame };
        self.by_name.remove(&page.name);
        self.ledger.ready -= page.size.gpu;
        self.ledger.leaving += page.size.gpu;
        self.totals.pages_out += 1;
        let share = page.size.gpu as f64 / self.limits.gpu.max(1) as f64;
        self.tight = (self.tight - share * LOOSER).max(0.0);
        self.frees.push(key);
    }

    /// Shows more detail wherever a whole page is ready for it.
    fn open(&mut self) {
        for (model, next, pack) in self.sides() {
            if self.ready(pack, COARSEST).is_none() {
                continue;
            }
            let head = self.packs[&pack].head.clone();
            if self.side(model, next).is_none() {
                let start = Shown {
                    pack,
                    cut: Cut::coarsest(&head.graph),
                };
                self.lease(pack, COARSEST, 1);
                let frame = self.frame;
                let entry = self.models.get_mut(&model).expect("it is there");
                entry.next = Some((start, frame));
            }
            let Some(list) = self.chosen.get(&plan_key(model, next)) else {
                continue;
            };
            // Coarse groups are last, and the ones under them wait for them.
            let groups: Vec<u32> = (0..list.len() as u32)
                .rev()
                .filter(|&g| list[g as usize] == Pick::Chosen)
                .collect();
            for group in groups {
                let may = self
                    .side(model, next)
                    .is_some_and(|s| s.cut.can_open(&head.graph, group));
                if !may || self.ready(pack, group + 1).is_none() {
                    continue;
                }
                let entry = self.models.get_mut(&model).expect("it is there");
                let side = match next {
                    false => entry.shown.as_mut(),
                    true => entry.next.as_mut().map(|(s, _)| s),
                };
                if side.is_some_and(|s| s.cut.open(&head.graph, group)) {
                    self.lease(pack, group + 1, 1);
                    if !next {
                        self.totals.opened += 1;
                        self.changes.push(Change::Open { model, group });
                    }
                }
            }
        }
    }

    /// Puts a newer bake on show once it has caught up, all at once.
    fn swap(&mut self) {
        let mut keys: Vec<ModelKey> = self.models.keys().copied().collect();
        keys.sort_unstable();
        for model in keys {
            let entry = &self.models[&model];
            let Some((next, since)) = &entry.next else {
                continue;
            };
            let behind = self.chosen.get(&plan_key(model, true)).is_some_and(|list| {
                list.iter()
                    .enumerate()
                    .any(|(g, p)| *p == Pick::Chosen && !next.cut.is_open(g as u32))
            });
            // The old one's detail may be what keeps the new one out.
            let late = self.frame - since > CATCH_UP;
            if entry.shown.is_some() && behind && !late {
                continue;
            }
            let entry = self.models.get_mut(&model).expect("it is there");
            let (next, _) = entry.next.take().expect("just seen");
            self.changes.push(Change::Start {
                model,
                pack: next.pack,
            });
            self.changes.extend(
                // Coarsest first, so that each step finds what it replaces.
                (next.cut.opened().collect::<Vec<_>>().into_iter().rev())
                    .map(|group| Change::Open { model, group }),
            );
            let old = entry.shown.replace(next);
            if let Some(list) = self.chosen.remove(&ModelKey(model.0 | NEXT)) {
                self.standing.insert(model, tally(&list));
                self.chosen.insert(model, list);
            }
            if let Some(old) = old {
                self.let_go(&old);
                self.leave_pack(old.pack);
            }
        }
    }

    fn judge(&mut self, want: &dyn Fn(ModelKey, &Head, u32) -> Want) {
        let (mut behind, mut squeezed) = (false, false);
        for (&model, entry) in &self.models {
            let Some(shown) = &entry.shown else {
                behind = true;
                continue;
            };
            let head = &self.packs[&shown.pack].head;
            let list = self.chosen.get(&model);
            let mut standing = self.standing.get(&model).copied().unwrap_or_default();
            standing.open = shown.cut.open_count() as u32;
            standing.worst = 0.0;
            for g in (0..head.graph.groups.len() as u32).filter(|&g| {
                !shown.cut.is_open(g)
                    && head.graph.above_of(g).iter().all(|&a| shown.cut.is_open(a))
            }) {
                // Right up against it there is no telling.
                let pixels = want(model, head, g).pixels.min(MOST_PIXELS);
                standing.worst = standing.worst.max(pixels);
                match list.map(|list| list[g as usize]) {
                    Some(Pick::Chosen) => behind = true,
                    Some(Pick::NoRoom) => squeezed = true,
                    _ => {}
                }
            }
            self.standing.insert(model, standing);
        }
        self.totals.behind += behind as u64;
        self.totals.squeezed += squeezed as u64;
    }

    // --- What the player says and does ------------------------------------

    /// Pages to read, the most wanted first. Each must be answered with
    /// [`Self::unpacked`] or [`Self::failed`], wanted or not.
    pub fn take_reads(&mut self) -> Vec<Read> {
        let reads = std::mem::take(&mut self.reads);
        for read in &reads {
            if let Some(page) = self.pages.get_mut(&read.key) {
                page.asked = true;
            }
        }
        reads
    }

    /// Changes to what is drawn, to be made in order before the next picture.
    pub fn take_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    /// Pages to take off the GPU, or never to send.
    pub fn take_frees(&mut self) -> Vec<PageKey> {
        std::mem::take(&mut self.frees)
    }

    /// A page was read, checked and unpacked. False when nobody wants it any
    /// more: the player drops it.
    pub fn unpacked(&mut self, key: PageKey) -> bool {
        let Some(page) = self.pages.get_mut(&key) else {
            self.totals.stale += 1;
            return false;
        };
        let State::Reading { dropped } = page.state else {
            self.totals.stale += 1;
            return false;
        };
        self.totals.read += page.size.read;
        // It can be read after all, so what went wrong before doesn't count.
        let (pack, at) = page.from;
        if let Some(pack) = self.packs.get_mut(&pack) {
            pack.failed.remove(&at);
        }
        if dropped {
            self.totals.stale += 1;
            self.forget(key);
            return false;
        }
        self.ledger.reading -= page.size.read + page.size.gpu;
        self.ledger.waiting += page.size.gpu;
        page.state = State::Unpacked;
        true
    }

    /// A page could not be read, or wasn't what the head said it was.
    pub fn failed(&mut self, read: Read) {
        let Some(page) = self.pages.get(&read.key) else {
            self.totals.stale += 1;
            return;
        };
        if !matches!(page.state, State::Reading { .. }) {
            return;
        }
        self.totals.failed += 1;
        self.forget(read.key);
        if let Some(pack) = self.packs.get_mut(&read.pack) {
            let failure = pack
                .failed
                .entry(read.page)
                .or_insert(Failure { tries: 0, until: 0 });
            failure.tries += 1;
            failure.until = self.frame + (AGAIN << failure.tries.min(6));
        }
    }

    /// Pages to send this frame, within what a frame may send. One always
    /// goes, or a page bigger than that would never.
    pub fn take_uploads(&mut self) -> Vec<PageKey> {
        let mut list: Vec<(PageKey, u64)> = self
            .pages
            .iter()
            .filter(|(_, p)| p.state == State::Unpacked)
            .map(|(&key, p)| (key, p.size.gpu))
            .collect();
        list.sort_unstable();
        let mut sent = 0;
        let mut out = Vec::new();
        for (key, bytes) in list {
            if sent > 0 && sent + bytes > self.limits.upload {
                break;
            }
            sent += bytes;
            let page = self.pages.get_mut(&key).expect("just listed");
            page.state = State::Sent;
            self.ledger.copies += bytes;
            out.push(key);
        }
        self.totals.sent += sent;
        self.peak();
        out
    }

    /// The renderer has a page where it can draw it, as of the picture it is
    /// working on.
    pub fn uploaded(&mut self, key: PageKey) {
        let Some(page) = self.pages.get_mut(&key).filter(|p| p.state == State::Sent) else {
            self.totals.stale += 1;
            return;
        };
        page.state = State::Ready;
        page.copy = Some(self.frame);
        self.ledger.waiting -= page.size.gpu;
        self.ledger.arriving -= page.size.gpu;
        self.ledger.ready += page.size.gpu;
        self.totals.pages_in += 1;
    }

    /// The renderer had no place for a page, or lost it.
    pub fn refused(&mut self, key: PageKey) {
        if self.pages.get(&key).is_some_and(|p| p.state == State::Sent) {
            let page = self.pages.get_mut(&key).expect("just seen");
            let bytes = page.size.gpu;
            page.state = State::Leaving { frame: self.frame };
            page.copy = Some(self.frame);
            let name = page.name;
            self.by_name.remove(&name);
            self.ledger.waiting -= bytes;
            self.ledger.arriving -= bytes;
            self.ledger.leaving += bytes;
            self.totals.refused += 1;
            self.frees.push(key);
            // More that was on its way then tells nothing new.
            if self.frame >= self.hold {
                self.full = true;
                self.hold = self.frame + AGAIN;
            }
        }
    }

    /// The frame being planned, to hand back to [`Self::finished`].
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// The GPU is done with everything up to `frame`.
    pub fn finished(&mut self, frame: u64) {
        self.done = self.done.max(frame);
        self.settle();
    }

    /// Gives back bytes nothing can be using any more.
    fn settle(&mut self) {
        let done = self.done;
        let ledger = &mut self.ledger;
        self.pages.retain(|_, page| {
            if page.copy.is_some_and(|frame| frame <= done) {
                page.copy = None;
                ledger.copies -= page.size.gpu;
            }
            match page.state {
                State::Leaving { frame } if frame <= done && page.copy.is_none() => {
                    ledger.leaving -= page.size.gpu;
                    false
                }
                _ => true,
            }
        });
    }

    fn peak(&mut self) {
        self.totals.peak_gpu = self.totals.peak_gpu.max(self.ledger.gpu());
        self.totals.peak_cpu = self.totals.peak_cpu.max(self.ledger.cpu());
    }

    /// The GPU lost everything. Models start again from nothing, and their
    /// old detail isn't shown in the meantime, since there isn't any.
    pub fn lost(&mut self) {
        let models: Vec<ModelKey> = self.models.keys().copied().collect();
        for key in models {
            let entry = self.models.get_mut(&key).expect("just listed");
            let (shown, next) = (entry.shown.take(), entry.next.take());
            let wanted = entry.wanted;
            if let Some(shown) = shown
                && shown.pack != wanted
            {
                self.leave_pack(shown.pack);
            }
            drop(next);
        }
        for page in self.pages.values_mut() {
            page.leases = 0;
        }
        let on_gpu: Vec<PageKey> = (self.pages.iter())
            .filter(|(_, p)| !matches!(p.state, State::Reading { .. } | State::Unpacked))
            .map(|(&key, _)| key)
            .collect();
        for key in on_gpu {
            let page = self.pages.remove(&key).expect("just listed");
            if self.by_name.get(&page.name) == Some(&key) {
                self.by_name.remove(&page.name);
            }
            if page.copy.is_some() || page.state == State::Sent {
                self.ledger.copies -= page.size.gpu;
            }
            match page.state {
                State::Sent => {
                    self.ledger.waiting -= page.size.gpu;
                    self.ledger.arriving -= page.size.gpu;
                }
                State::Ready => self.ledger.ready -= page.size.gpu,
                // Said to be let go already.
                _ => {
                    self.ledger.leaving -= page.size.gpu;
                    continue;
                }
            }
            self.frees.push(key);
        }
        self.changes.clear();
    }

    // --- Questions --------------------------------------------------------

    /// Why the piece drawn as `cluster` isn't finer.
    pub fn why(&self, model: ModelKey, cluster: u32) -> Option<Coarse> {
        let (pack, _) = self.shown(model)?;
        let pack = &self.packs[&pack];
        let group = pack.head.graph.clusters.get(cluster as usize)?.maker;
        if group == crate::cut::NONE {
            return Some(Coarse::Finest);
        }
        Some(match self.chosen.get(&model)?.get(group as usize)? {
            Pick::Enough => Coarse::Enough,
            Pick::NoRoom => Coarse::Budget,
            Pick::Broken => Coarse::Broken,
            Pick::Chosen => match self.by_name.get(&pack.names[group as usize + 1]) {
                Some(_) => Coarse::Loading,
                None if pack.failed.contains_key(&(group + 1)) => Coarse::Broken,
                None => Coarse::Queued,
            },
        })
    }

    /// Whether the pack a model waits for can't show even its coarsest level,
    /// and nothing older is on show.
    pub fn hopeless(&self, model: ModelKey) -> bool {
        self.models.get(&model).is_some_and(|entry| {
            entry.shown.is_none()
                && (self.packs.get(&entry.wanted))
                    .and_then(|pack| pack.failed.get(&COARSEST))
                    .is_some_and(|failure| failure.tries >= TRIES)
        })
    }

    /// Pages being read, and chosen ones that aren't asked for yet.
    pub fn waiting(&self) -> (u32, u32) {
        let reading = (self.pages.values())
            .filter(|page| matches!(page.state, State::Reading { .. }))
            .count();
        let queued = (self.order.iter())
            .filter(|(pack, group)| {
                (self.packs.get(pack))
                    .is_some_and(|p| !self.by_name.contains_key(&p.names[*group as usize + 1]))
            })
            .count();
        (reading as u32, queued as u32)
    }

    /// Adds everything up again and compares it with the books.
    pub fn audit(&self) -> Result<(), String> {
        let mut sum = Ledger {
            heads: self.packs.values().map(|p| p.memory).sum(),
            ..Ledger::default()
        };
        for page in self.pages.values() {
            let gpu = page.size.gpu;
            match page.state {
                State::Reading { .. } => {
                    sum.reading += page.size.read + gpu;
                    sum.arriving += gpu;
                }
                State::Unpacked => {
                    sum.waiting += gpu;
                    sum.arriving += gpu;
                }
                State::Sent => {
                    sum.waiting += gpu;
                    sum.copies += gpu;
                    sum.arriving += gpu;
                }
                State::Ready => sum.ready += gpu,
                State::Leaving { .. } => sum.leaving += gpu,
            }
            if page.copy.is_some() {
                sum.copies += gpu;
            }
        }
        if sum != self.ledger {
            return Err(format!(
                "the books say {:?}, it comes to {sum:?}",
                self.ledger
            ));
        }
        let mut leases: HashMap<[u8; 32], u32> = HashMap::new();
        for entry in self.models.values() {
            let sides = entry
                .shown
                .iter()
                .chain(entry.next.as_ref().map(|(s, _)| s));
            for side in sides {
                let pack = &self
                    .packs
                    .get(&side.pack)
                    .ok_or("a model shows a pack that is gone")?;
                for page in side.cut.opened().map(|g| g + 1).chain([COARSEST]) {
                    *leases.entry(pack.names[page as usize]).or_default() += 1;
                    if self.ready(side.pack, page).is_none() {
                        return Err(format!("page {page} is on show and isn't ready"));
                    }
                }
            }
        }
        let queued: HashSet<PageKey> = self.reads.iter().map(|read| read.key).collect();
        for (key, page) in &self.pages {
            if matches!(page.state, State::Reading { .. }) && !page.asked && !queued.contains(key) {
                return Err("a page waits to be read and nobody was asked".into());
            }
        }
        for page in self.pages.values() {
            let has = match page.state {
                State::Leaving { .. } => 0,
                _ => leases.get(&page.name).copied().unwrap_or(0),
            };
            if page.leases != has {
                return Err(format!("a page has {} leases and {has} users", page.leases));
            }
        }
        Ok(())
    }
}

fn sizes_of(head: &Head) -> Vec<Size> {
    (0..head.pages.len() as u32)
        .map(|page| {
            let row = &head.pages[page as usize];
            Size {
                gpu: head.gpu_bytes(page),
                read: row.stored as u64 + row.raw as u64,
            }
        })
        .collect()
}

/// A pack's tables: a few words a page on top of the head's.
fn tables(head: &Head) -> u64 {
    head.memory() + head.pages.len() as u64 * 96
}

/// What packs can't do without, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Need {
    pub gpu: u64,
    pub cpu: u64,
}

impl Need {
    /// What these packs take together, before any of them is opened by a
    /// [`Keeper`]. An export asks this.
    pub fn of<'a>(heads: impl Iterator<Item = &'a Head> + Clone) -> Self {
        let sizes: Vec<Vec<Size>> = heads.clone().map(sizes_of).collect();
        need(|| sizes.iter().map(|s| &s[..]), heads.map(tables).sum())
    }

    /// Nothing when it fits, and otherwise what to raise.
    pub fn fit(&self, limits: &Limits) -> Result<(), String> {
        let text = |bytes: u64| format!("{:.1} MiB", bytes as f64 / (1 << 20) as f64);
        if self.gpu > limits.gpu {
            return Err(format!(
                "Detail streaming needs {} on the graphics card to start and {} is set aside: \
                 raise Graphics memory in the Detail panel",
                text(self.gpu),
                text(limits.gpu)
            ));
        }
        if self.cpu > limits.cpu {
            return Err(format!(
                "Detail streaming needs {} of memory to start and {} is set aside: \
                 raise Loading memory in the Detail panel",
                text(self.cpu),
                text(limits.cpu)
            ));
        }
        Ok(())
    }
}

fn need<'a, I: Iterator<Item = &'a [Size]>>(packs: impl Fn() -> I, tables: u64) -> Need {
    let most = |of: fn(&Size) -> u64| packs().flatten().map(of).max().unwrap_or(0);
    let floor: u64 = packs().map(|sizes| sizes[0].gpu).sum();
    Need {
        gpu: ((floor + most(|s| s.gpu)) as f64 / PLAN).ceil() as u64,
        cpu: tables + most(Size::path),
    }
}

fn tally(list: &[Pick]) -> Standing {
    let count = |pick| list.iter().filter(|p| **p == pick).count() as u32;
    Standing {
        wanted: count(Pick::Chosen),
        squeezed: count(Pick::NoRoom),
        ..Standing::default()
    }
}

/// Plans for a pack getting ready are kept beside the model's own.
const NEXT: u32 = 1 << 31;

fn plan_key(model: ModelKey, next: bool) -> ModelKey {
    ModelKey(model.0 | if next { NEXT } else { 0 })
}

/// Names a page by what it unpacks to: its bytes, the grid, and what each
/// cluster's corners carry.
fn name_of(head: &Head, page: u32) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(head.pages[page as usize].digest);
    hash.update(head.about.lattice.step.to_le_bytes());
    hash.update(head.about.lattice.uv_step.to_le_bytes());
    // Which of its clusters are drawn together is part of what it is.
    for piece in head.pieces(page) {
        hash.update((piece.clusters.len() as u32).to_le_bytes());
        for cluster in piece.clusters {
            hash.update((cluster - head.clusters_of(page).start as u32).to_le_bytes());
        }
    }
    for cluster in &head.graph.clusters[head.clusters_of(page)] {
        let has = head.about.materials[cluster.material as usize].has;
        hash.update([
            has.tangent as u8,
            has.uv as u8,
            has.uv1 as u8,
            has.color as u8,
        ]);
        hash.update(cluster.corners.to_le_bytes());
    }
    hash.finalize().into()
}

/// The plainest way to weigh a group: how far off it is, whoever looks.
pub fn by_error(group: &GroupRow) -> Want {
    Want {
        pixels: group.error as f32,
        rank: group.error as f32,
    }
}

/// Groups that could be opened next.
pub fn frontier<'a>(graph: &'a Graph, cut: &'a Cut) -> impl Iterator<Item = u32> + 'a {
    (0..graph.groups.len() as u32).filter(|&g| cut.can_open(graph, g))
}
