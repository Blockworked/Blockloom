//! Plays the part of the player and the graphics card, badly: reads come back
//! late, out of order, broken or not at all, the camera jumps about, models
//! come and go and packs are replaced halfway.

mod common;

use blockloom_geometry::bake::{Old, Settings};
use blockloom_geometry::budget::{
    Change, Coarse, Keeper, Limits, ModelKey, PackKey, PageKey, Read, Want,
};
use blockloom_geometry::cut::{NONE, covers};
use blockloom_geometry::edit::Stroke;
use blockloom_geometry::pack::Head;
use common::*;
use glam::DVec3;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

fn small() -> Settings {
    Settings {
        cluster: 128,
        ..Settings::default()
    }
}

/// A model, and the same one after a stroke.
static PACKS: LazyLock<[Arc<Head>; 2]> = LazyLock::new(|| {
    let source = boulder(200);
    let first = fresh(&source, &small());
    let stroke = Stroke {
        at: [1.0, 0.1, 0.0],
        radius: 0.3,
        push: [0.12, 0.0, 0.0],
    };
    let second = packed(&source, &[stroke], &small(), &Old::open(&first).unwrap());
    [first, second].map(|file| Arc::new(open(&file).head))
});

fn all_bytes(head: &Head) -> u64 {
    (0..head.pages.len() as u32)
        .map(|p| head.gpu_bytes(p))
        .sum()
}

struct Player {
    keeper: Keeper,
    dice: Dice,
    eyes: HashMap<ModelKey, DVec3>,
    /// Clusters each model draws, as the changes say.
    drawn: HashMap<ModelKey, (PackKey, HashSet<u32>)>,
    /// What the graphics card holds.
    card: HashMap<PageKey, u64>,
    /// Bytes of every page asked for, and of the ones let go from the card,
    /// with the frame that may still draw them.
    bytes: HashMap<PageKey, u64>,
    leaving: Vec<(u64, u64)>,
    gone: HashSet<PageKey>,
    sending: Vec<(u64, PageKey)>,
    reading: Vec<(u64, Read)>,
    frame: u64,
    slow: usize,
    breaks: f64,
    /// Frames the card is behind.
    lag: u64,
    /// How often the card has no place for a page.
    full: f64,
    /// Bytes the card can really place, of those it was given.
    places: u64,
}

impl Player {
    fn new(limits: Limits, seed: u64) -> Self {
        Self {
            keeper: Keeper::new(limits),
            dice: Dice(seed),
            eyes: HashMap::new(),
            drawn: HashMap::new(),
            card: HashMap::new(),
            bytes: HashMap::new(),
            leaving: Vec::new(),
            gone: HashSet::new(),
            sending: Vec::new(),
            reading: Vec::new(),
            frame: 0,
            slow: 3,
            breaks: 0.0,
            lag: 2,
            full: 0.0,
            places: u64::MAX,
        }
    }

    fn stand(&mut self, pack: PackKey, eye: DVec3) -> ModelKey {
        let model = self.keeper.add_model(pack);
        self.eyes.insert(model, eye);
        model
    }

    fn step(&mut self) {
        self.frame += 1;
        let eyes = self.eyes.clone();
        self.keeper
            .plan(&|model, head, group| want(head, group, eyes[&model]));
        for read in self.keeper.take_reads() {
            let size = (self.keeper.head(read.pack)).map_or(0, |head| head.gpu_bytes(read.page));
            self.bytes.insert(read.key, size);
            let wait = self.dice.below(self.slow + 1) as u64;
            self.reading.push((self.frame + wait, read));
        }
        self.show();
        for key in self.keeper.take_frees() {
            if self.card.remove(&key).is_some() {
                self.leaving.push((self.keeper.frame(), self.bytes[&key]));
            }
            self.sending.retain(|(_, k)| *k != key);
            assert!(self.gone.insert(key), "a page was let go twice");
        }
        let now = self.frame;
        let (back, wait): (Vec<_>, Vec<_>) = self.reading.drain(..).partition(|(at, _)| *at <= now);
        self.reading = wait;
        for (_, read) in back {
            if self.dice.next() < self.breaks {
                self.keeper.failed(read);
            } else {
                self.keeper.unpacked(read.key);
            }
        }
        for key in self.keeper.take_uploads() {
            let wait = self.dice.below(3) as u64;
            self.sending.push((now + wait, key));
        }
        let (here, wait): (Vec<_>, Vec<_>) = self.sending.drain(..).partition(|(at, _)| *at <= now);
        self.sending = wait;
        for (_, key) in here {
            let held = self.keeper.ledger();
            if held.ready + held.leaving > self.places || self.dice.next() < self.full {
                self.keeper.refused(key);
                continue;
            }
            self.card.insert(key, now);
            self.keeper.uploaded(key);
        }
        let done = self.keeper.frame().saturating_sub(self.lag);
        self.keeper.finished(done);
        self.leaving.retain(|(frame, _)| *frame > done);
        let drawn: u64 = self.leaving.iter().map(|(_, bytes)| bytes).sum();
        assert!(
            self.keeper.ledger().leaving >= drawn,
            "room was given away that the card still uses"
        );
        self.check();
    }

    fn show(&mut self) {
        for change in self.keeper.take_changes() {
            match change {
                Change::Start { model, pack } => {
                    let head = self.keeper.head(pack).unwrap();
                    self.drawn
                        .insert(model, (pack, (0..head.graph.coarsest).collect()));
                }
                Change::Open { model, group } | Change::Close { model, group } => {
                    // A later change may have put another pack on show, which
                    // is fine as long as this one could be followed.
                    let (pack, set) = self.drawn.get_mut(&model).unwrap();
                    let Some(head) = self.keeper.head(*pack) else {
                        continue;
                    };
                    let coarse = head.graph.coarse_of(group).to_vec();
                    let fine: Vec<u32> = head.graph.fine_of(group).collect();
                    let opens = matches!(change, Change::Open { .. });
                    let (out, in_) = if opens {
                        (coarse, fine)
                    } else {
                        (fine, coarse)
                    };
                    for c in out {
                        assert!(set.remove(&c), "nothing to take away");
                    }
                    for c in in_ {
                        assert!(set.insert(c), "already there");
                    }
                }
            }
        }
    }

    /// What must hold on every frame, whatever went wrong.
    fn check(&mut self) {
        self.keeper.audit().unwrap();
        let (ledger, limits) = (self.keeper.ledger(), *self.keeper.limits());
        assert!(ledger.gpu() <= limits.gpu, "{ledger:?}");
        assert!(ledger.cpu() <= limits.cpu, "{ledger:?}");
        for (&model, (pack, set)) in &self.drawn {
            let (shown, cut) = self.keeper.shown(model).unwrap();
            assert_eq!(shown, *pack);
            let head = self.keeper.head(shown).unwrap();
            let open: Vec<u32> = cut.opened().collect();
            let drawn: Vec<u32> = set.iter().copied().collect();
            covers(&head.graph, &open, &drawn).unwrap();
            for c in drawn {
                let user = head.graph.clusters[c as usize].user;
                let page = if user == NONE { 0 } else { user + 1 };
                let key = self
                    .keeper
                    .ready(shown, page)
                    .expect("what is drawn is ready");
                assert!(self.card.contains_key(&key), "what is drawn is on the card");
            }
        }
    }

    fn settle(&mut self) {
        for _ in 0..2000 {
            self.step();
            let idle = self.reading.is_empty() && self.sending.is_empty();
            if idle && self.frame.is_multiple_of(8) && self.behind() == 0 {
                break;
            }
        }
    }

    fn until(&mut self, model: ModelKey, pack: PackKey) {
        for _ in 0..3000 {
            if self.keeper.shown(model).is_some_and(|(p, _)| p == pack) {
                return;
            }
            self.step();
        }
        panic!("it never got its new pack");
    }

    fn behind(&self) -> u32 {
        self.eyes
            .keys()
            .map(|&m| {
                let s = self.keeper.standing(m);
                s.wanted.saturating_sub(s.open) + self.keeper.shown(m).is_none() as u32
            })
            .sum()
    }
}

fn want(head: &Head, group: u32, eye: DVec3) -> Want {
    let g = &head.graph.groups[group as usize];
    let step = head.about.lattice.size();
    let gap = ((DVec3::from(g.centre) * step - eye).length() - g.radius * step).max(1e-4);
    let pixels = (900.0 * g.error * step / gap) as f32;
    Want {
        pixels,
        rank: pixels,
    }
}

fn limits(head: &Head, share: f64) -> Limits {
    let gpu = (all_bytes(head) as f64 * share) as u64;
    Limits {
        gpu,
        cpu: 4 << 20,
        upload: 200 << 10,
        reads: 6,
        pixels: 1.0,
    }
}

#[test]
fn a_pack_four_times_its_memory_is_walked_around() {
    let head = &PACKS[0];
    let mut player = Player::new(limits(head, 0.25), 1);
    let pack = player.keeper.add_pack(head.clone()).unwrap();
    let model = player.stand(pack, DVec3::X * 1.3);
    player.settle();
    let near = player.keeper.standing(model);
    for turn in 0..900 {
        let a = turn as f64 * 0.02;
        player.eyes.insert(
            model,
            DVec3::new(a.cos(), 0.2 * (a * 0.7).sin(), a.sin()) * 1.25,
        );
        player.step();
    }
    player.settle();
    let totals = player.keeper.totals();
    println!("{near:?}\n{totals:?}");
    assert!(totals.pages_out > 20, "pages were let go");
    assert!(
        totals.sent > all_bytes(head),
        "it went through more than all of it"
    );
    assert!(totals.peak_gpu <= player.keeper.limits().gpu);
    // Far off, it needs next to nothing.
    player.eyes.insert(model, DVec3::X * 4000.0);
    player.settle();
    assert_eq!(player.keeper.standing(model).open, 0);
}

#[test]
fn nothing_breaks_whatever_goes_wrong() {
    for seed in 0..24 {
        let share = [0.15, 0.25, 0.5, 1.5][seed as usize % 4];
        let mut player = Player::new(limits(&PACKS[0], share), seed * 977 + 13);
        player.slow = [0, 2, 12][seed as usize % 3];
        player.breaks = [0.0, 0.1, 0.4][seed as usize / 3 % 3];
        player.lag = 1 + seed % 4;
        player.full = [0.0, 0.0, 0.05][seed as usize % 3];
        let mut latest = player.keeper.add_pack(PACKS[0].clone()).unwrap();
        let mut models = vec![player.stand(latest, DVec3::X * 1.3)];
        for _ in 0..500 {
            let any = models[player.dice.below(models.len())];
            match player.dice.below(40) {
                0..3 => {
                    // A jump, perhaps right up to it.
                    let way = DVec3::new(
                        player.dice.next() - 0.5,
                        player.dice.next() - 0.5,
                        player.dice.next() - 0.5,
                    );
                    let far = 1.1 + player.dice.next().powi(4) * 60.0;
                    player.eyes.insert(any, way.normalize_or(DVec3::X) * far);
                }
                3 if models.len() < 4 => models.push(player.stand(latest, DVec3::Y * 1.4)),
                4 if models.len() > 1 => {
                    let gone = models.remove(player.dice.below(models.len()));
                    player.keeper.remove_model(gone);
                    player.eyes.remove(&gone);
                    player.drawn.remove(&gone);
                }
                5 => {
                    let head = PACKS[player.dice.below(2)].clone();
                    if let Ok(pack) = player.keeper.add_pack(head) {
                        for &model in &models {
                            player.keeper.change_pack(model, pack);
                        }
                        latest = pack;
                    }
                }
                6 if player.dice.next() < 0.1 => {
                    player.keeper.lost();
                    player.drawn.clear();
                    player.card.clear();
                    player.leaving.clear();
                }
                _ => {}
            }
            player.step();
        }
        for &model in &models {
            player.keeper.remove_model(model);
            player.eyes.remove(&model);
            player.drawn.remove(&model);
        }
        player.slow = 0;
        player.breaks = 0.0;
        player.step();
        player.step();
    }
}

#[test]
fn a_bake_that_changed_one_place_loads_only_that_place() {
    let mut player = Player::new(limits(&PACKS[0], 2.5), 4);
    let first = player.keeper.add_pack(PACKS[0].clone()).unwrap();
    let model = player.stand(first, DVec3::X * 1.25);
    player.settle();
    let before = player.keeper.totals().pages_in;
    let open = player.keeper.standing(model).open;
    let second = player.keeper.add_pack(PACKS[1].clone()).unwrap();
    player.keeper.change_pack(model, second);
    // The old detail stays until all of the new is there.
    let mut least = open;
    while player.keeper.shown(model).unwrap().0 == first {
        player.step();
        least = least.min(player.keeper.standing(model).open);
    }
    let now = player.keeper.standing(model);
    let loaded = player.keeper.totals().pages_in - before;
    println!("{open} groups open, never under {least}; {loaded} pages loaded, {now:?}");
    assert!(least >= open * 9 / 10, "detail was kept");
    assert!(now.open >= now.wanted);
    assert!(
        loaded * 3 < now.open as u64 * 2,
        "{loaded} of {} pages",
        now.open
    );
    assert!(player.keeper.head(first).is_none(), "the old one is gone");
}

#[test]
fn a_broken_page_leaves_coarse_detail_and_says_why() {
    let mut player = Player::new(limits(&PACKS[0], 3.0), 9);
    let pack = player.keeper.add_pack(PACKS[0].clone()).unwrap();
    let model = player.stand(pack, DVec3::X * 1.2);
    let graph = PACKS[0].graph.clone();
    // A group in the middle of the levels never reads.
    let bad = (graph.groups.len() as u32 / 2..graph.groups.len() as u32)
        .find(|&g| graph.above_of(g).len() == 1 && graph.below_of(g).count() > 0)
        .unwrap();
    for _ in 0..3000 {
        player.frame += 1;
        let eyes = player.eyes.clone();
        player.keeper.plan(&|m, head, g| want(head, g, eyes[&m]));
        player.show();
        for read in player.keeper.take_reads() {
            if read.page == bad + 1 {
                player.keeper.failed(read);
            } else {
                player.keeper.unpacked(read.key);
            }
        }
        for key in player.keeper.take_uploads() {
            player.card.insert(key, 0);
            player.keeper.uploaded(key);
        }
        player.keeper.take_frees();
        player.keeper.finished(player.keeper.frame());
    }
    player.keeper.audit().unwrap();
    assert!(!player.keeper.shown(model).unwrap().1.is_open(bad));
    println!(
        "{bad} of {}: {:?}",
        graph.groups.len(),
        player.keeper.standing(model)
    );
    assert!(player.keeper.standing(model).open > 5, "the rest is fine");
    let why: Vec<_> = graph
        .coarse_of(bad)
        .iter()
        .filter_map(|&c| player.keeper.why(model, c))
        .collect();
    assert!(why.iter().all(|w| *w == Coarse::Broken), "{why:?}");
    assert_eq!(
        player.keeper.totals().failed,
        4,
        "it isn't asked for for ever"
    );
}

#[test]
fn standing_at_the_edge_does_not_flicker() {
    let mut player = Player::new(limits(&PACKS[0], 2.0), 2);
    let pack = player.keeper.add_pack(PACKS[0].clone()).unwrap();
    let model = player.stand(pack, DVec3::X * 1.8);
    player.settle();
    let before = player.keeper.totals();
    for i in 0..400 {
        // A head that moves a centimetre, back and forth.
        player
            .eyes
            .insert(model, DVec3::X * (1.8 + 0.01 * (i as f64 * 0.9).sin()));
        player.step();
    }
    let after = player.keeper.totals();
    let swaps = after.opened - before.opened + after.closed - before.closed;
    println!("{swaps} swaps in 400 frames");
    assert!(swaps <= 12, "{swaps}");
}

#[test]
fn the_same_pages_are_shared_by_models() {
    let mut player = Player::new(limits(&PACKS[0], 1.2), 3);
    let pack = player.keeper.add_pack(PACKS[0].clone()).unwrap();
    for _ in 0..3 {
        player.stand(pack, DVec3::X * 1.25);
    }
    player.settle();
    let held = player.keeper.ledger().ready;
    assert!(held <= all_bytes(&PACKS[0]), "{held}");
}

#[test]
fn too_little_memory_is_refused_with_what_would_do() {
    let mut keeper = Keeper::new(Limits {
        gpu: 20 << 10,
        ..limits(&PACKS[0], 1.0)
    });
    let error = keeper.add_pack(PACKS[0].clone()).unwrap_err();
    assert!(error.contains("raise Graphics memory"), "{error}");
    let mut keeper = Keeper::new(Limits {
        cpu: 20 << 10,
        ..limits(&PACKS[0], 1.0)
    });
    let error = keeper.add_pack(PACKS[0].clone()).unwrap_err();
    assert!(error.contains("raise Loading memory"), "{error}");
    assert_eq!(keeper.ledger(), Default::default());
}

#[test]
fn a_tiny_budget_still_moves() {
    let head = &PACKS[0];
    let biggest = (0..head.pages.len() as u32)
        .map(|p| head.gpu_bytes(p))
        .max()
        .unwrap();
    let mut player = Player::new(
        Limits {
            gpu: head.gpu_bytes(0) + biggest * 6,
            ..limits(head, 1.0)
        },
        6,
    );
    let pack = player.keeper.add_pack(head.clone()).unwrap();
    let model = player.stand(pack, DVec3::X * 1.2);
    for i in 0..600 {
        if i % 60 == 0 {
            let side = if i % 120 == 0 { DVec3::X } else { DVec3::NEG_X };
            player.eyes.insert(model, side * 1.2);
        }
        player.step();
    }
    let totals = player.keeper.totals();
    println!("{totals:?}");
    assert!(
        totals.squeezed > 100 && totals.pages_out > 5 && player.keeper.standing(model).open > 0
    );
}

/// Free bytes in many small gaps are no place for a page. It has to settle
/// for less and not go on asking.
#[test]
fn a_card_that_is_full_sooner_than_it_says_comes_to_rest() {
    let head = &PACKS[0];
    let limits = Limits {
        gpu: all_bytes(head) / 3,
        ..limits(head, 1.0)
    };
    let mut player = Player::new(limits, 8);
    player.places = limits.gpu * 7 / 10;
    let pack = player.keeper.add_pack(head.clone()).unwrap();
    let model = player.stand(pack, DVec3::X * 1.1);
    for _ in 0..3000 {
        player.step();
    }
    let before = player.keeper.totals();
    for _ in 0..3000 {
        player.step();
    }
    let after = player.keeper.totals();
    println!("{before:?}\n{after:?}");
    assert!(before.refused > 0, "it never happened");
    assert!(after.refused - before.refused <= 3);
    assert_eq!(player.behind(), 0);
    assert!(player.keeper.ledger().ready > limits.gpu / 2);
    assert!(player.keeper.standing(model).open > 0);
}

static SMALLER: LazyLock<Arc<Head>> =
    LazyLock::new(|| Arc::new(open(&fresh(&boulder(40), &small())).head));

/// A reimport while the old bake is still being read: what was asked for and
/// not yet begun must not stay on the books.
#[test]
fn replacing_a_model_halfway_leaves_nothing_behind() {
    for seed in 0..40 {
        let head = &PACKS[0];
        let mut player = Player::new(
            Limits {
                reads: 1 + seed as usize % 8,
                ..limits(head, 2.0)
            },
            seed,
        );
        player.slow = seed as usize % 7;
        let first = player.keeper.add_pack(head.clone()).unwrap();
        let model = player.stand(first, DVec3::X * 1.1);
        for _ in 0..1 + seed * 2 {
            player.step();
        }
        let second = player.keeper.add_pack(SMALLER.clone()).unwrap();
        player.keeper.change_pack(model, second);
        player.until(model, second);
        player.settle();
        let ledger = player.keeper.ledger();
        assert_eq!((ledger.reading, ledger.arriving), (0, 0), "seed {seed}");
        // And the old one can come back.
        let again = player.keeper.add_pack(head.clone()).unwrap();
        player.keeper.change_pack(model, again);
        player.until(model, again);
        player.settle();
        assert_eq!(player.behind(), 0, "seed {seed}");
        assert_eq!(player.keeper.shown(model).unwrap().0, again);
    }
}

#[test]
fn a_lowered_limit_is_kept_to_without_anything_moving() {
    let head = &PACKS[0];
    let mut player = Player::new(limits(head, 1.5), 3);
    let pack = player.keeper.add_pack(head.clone()).unwrap();
    let model = player.stand(pack, DVec3::X * 1.1);
    player.settle();
    let full = player.keeper.ledger().gpu();
    // `check` holds every frame to its limits, so it has a while to get there.
    let less = Limits {
        gpu: full / 3,
        ..*player.keeper.limits()
    };
    player.keeper.set_limits(less);
    for _ in 0..6 {
        player
            .keeper
            .plan(&|_, head, g| want(head, g, DVec3::X * 1.1));
        player.show();
        for key in player.keeper.take_frees() {
            player.card.remove(&key);
        }
        player.keeper.finished(player.keeper.frame());
    }
    assert!(player.keeper.ledger().gpu() <= less.gpu);
    assert!(player.keeper.enough().is_ok());
    player.settle();
    assert!(player.keeper.standing(model).open > 0);
    player.keeper.set_limits(Limits { gpu: 1, ..less });
    assert!(player.keeper.enough().is_err());
    player.keeper.remove_model(model);
    player.keeper.plan(&|_, _, _| Want::default());
    player.keeper.finished(player.keeper.frame());
    assert_eq!(player.keeper.ledger(), Default::default());
}

#[test]
fn a_page_that_reads_again_is_forgiven() {
    let head = &PACKS[0];
    let mut player = Player::new(limits(head, 2.0), 3);
    let pack = player.keeper.add_pack(head.clone()).unwrap();
    for round in 0..8 {
        let model = player.stand(pack, DVec3::X * 1.1);
        player.breaks = 0.2;
        for _ in 0..30 {
            player.step();
        }
        player.breaks = 0.0;
        player.settle();
        assert_eq!(player.behind(), 0, "round {round}");
        // Everything out again, with the pack kept open by another model.
        let other = player.stand(pack, DVec3::X * 1e6);
        player.keeper.remove_model(model);
        player.eyes.remove(&model);
        player.drawn.remove(&model);
        let all = *player.keeper.limits();
        player.keeper.set_limits(limits(head, 0.3));
        for _ in 0..6 {
            player.keeper.plan(&|_, _, _| Want::default());
            player.show();
            for key in player.keeper.take_frees() {
                player.card.remove(&key);
            }
            player.keeper.finished(player.keeper.frame());
        }
        player.keeper.set_limits(all);
        player.settle();
        player.eyes.insert(other, DVec3::X * 1e6);
    }
}

#[test]
fn a_model_whose_coarsest_page_is_gone_is_given_up_on() {
    let head = &PACKS[0];
    let mut player = Player::new(limits(head, 2.0), 3);
    player.breaks = 1.0;
    let pack = player.keeper.add_pack(head.clone()).unwrap();
    let model = player.stand(pack, DVec3::X * 1.1);
    player.step();
    assert!(!player.keeper.hopeless(model));
    for _ in 0..2000 {
        player.step();
    }
    assert!(player.keeper.hopeless(model));
}

#[test]
fn a_second_pack_cannot_take_what_the_first_one_reads_with() {
    let (big, tiny) = (PACKS[0].clone(), SMALLER.clone());
    let enough = |heads: &[&Head]| blockloom_geometry::budget::Need::of(heads.iter().copied()).cpu;
    let both = enough(&[&big, &tiny]);
    assert!(both > enough(&[&big]));
    for (cpu, fits) in [(both - 1, false), (both, true)] {
        let mut keeper = Keeper::new(Limits {
            cpu,
            ..limits(&big, 2.0)
        });
        keeper.add_pack(big.clone()).unwrap();
        assert_eq!(keeper.add_pack(tiny.clone()).is_ok(), fits);
    }
}

/// With no room for two whole versions the new one gets half of it, and not
/// what is left over.
#[test]
fn a_new_bake_in_full_memory_takes_over_with_half_the_detail_at_least() {
    let moved = {
        let mut source = boulder(200);
        for p in &mut source.parts[0].positions {
            *p *= 1.01;
        }
        Arc::new(open(&fresh(&source, &small())).head)
    };
    for share in [0.6, 1.2] {
        let mut player = Player::new(limits(&PACKS[0], share), 5);
        let old = player.keeper.add_pack(PACKS[0].clone()).unwrap();
        let model = player.stand(old, DVec3::X * 1.1);
        player.settle();
        for _ in 0..200 {
            player.step();
        }
        let before = player.keeper.standing(model).open;
        let new = player.keeper.add_pack(moved.clone()).unwrap();
        player.keeper.change_pack(model, new);
        while player.keeper.shown(model).unwrap().0 != new {
            player.step();
        }
        let after = player.keeper.standing(model).open;
        println!("{share}: {before} then {after}");
        assert!(after * 5 >= before * 2, "{share}: {before} then {after}");
    }
}

/// With as little of the computer's memory as will do, and a card that takes
/// pages slowly, so that many copies are on their way at once.
#[test]
fn loading_stays_within_its_memory_to_the_last_byte() {
    for (seed, room) in [(1, 1.0), (2, 1.3), (3, 2.0), (4, 3.0)] {
        let head = &PACKS[0];
        let need = blockloom_geometry::budget::Need::of([&**head].into_iter()).cpu;
        let mut player = Player::new(
            Limits {
                cpu: (need as f64 * room) as u64,
                ..limits(head, 2.0)
            },
            seed,
        );
        player.lag = 6;
        let pack = player.keeper.add_pack(head.clone()).unwrap();
        player.stand(pack, DVec3::X * 1.1);
        // Every step checks the limits.
        player.settle();
        for _ in 0..200 {
            player.step();
        }
        assert_eq!(player.behind(), 0, "{room}");
    }
}

/// Many pages are on their way when the card is full. That is one reason to
/// plan for less, not one each.
#[test]
fn a_burst_with_no_place_costs_little_detail() {
    let head = &PACKS[0];
    let limits = Limits {
        upload: 4 << 20,
        reads: 32,
        ..limits(head, 0.5)
    };
    let wanted = |full: f64| {
        let mut player = Player::new(limits, 21);
        let pack = player.keeper.add_pack(head.clone()).unwrap();
        let model = player.stand(pack, DVec3::X * 1.1);
        player.settle();
        // Turning round asks for much at once, and none of it has a place.
        player.eyes.insert(model, DVec3::X * -1.1);
        player.full = full;
        for _ in 0..20 {
            player.step();
        }
        let refused = player.keeper.totals().refused;
        (player.keeper.standing(model).wanted, refused)
    };
    let (calm, (burst, refused)) = (wanted(0.0).0, wanted(1.0));
    println!("{calm} groups wanted, {burst} after {refused} had no place");
    assert!(refused > 5);
    assert!(burst * 10 > calm * 8);
}
