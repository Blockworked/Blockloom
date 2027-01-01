//! Real-size stopped families. Every saved turn is a complete pending Living snapshot.

mod faults;
mod player;

use super::{CHILD, ROOT};
use crate::checkpoint::{
    Access, Book, Change, Event, Outcome, Phase, Point, Result, Session, Snapshot, Ticket,
    custody::Transfer::{self, *},
    disk,
    living::LivingRoom,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command, sync::OnceLock};

const CAP: u64 = 8_388_608;
const PENDING: u64 = 2 * (4 * disk::STEP + disk::TRIP);
const NORMAL: u64 = CAP - 2 * disk::TRIP - PENDING;
const DEPARTURE: u64 = CAP - disk::TRIP - PENDING;
const CHECKSUM: u64 = 32;

fn scratch() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("loom-cap-")
        .tempdir()
        .unwrap()
}

fn isolate(child: &mut Command, root: &Path) {
    let root = root.canonicalize().unwrap();
    assert_eq!(
        root.parent(),
        Some(std::env::temp_dir().canonicalize().unwrap().as_path())
    );
    assert!(
        root.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("loom-cap-")
    );
    child.current_dir(&root).env_clear();
    for var in ["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "SystemRoot"] {
        if let Some(value) = std::env::var_os(var) {
            child.env(var, value);
        }
    }
    for var in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TMP",
        "TEMP",
        "TMPDIR",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "BLOCKLOOM_DATA_DIR",
        "BLOCKLOOM_HUB_DIR",
    ] {
        child.env(var, &root);
    }
}

// This subset of the Supply wire format never dispatches a cart.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Supply {
    project: String,
    supply: LivingRoom,
    player: i8,
    broken: bool,
    cart: i8,
    route: String,
    coins: u8,
}

#[derive(Serialize)]
enum Step {
    Advance,
    Left,
    Right,
}

fn calendar(tick: u8) -> &'static LivingRoom {
    static CUTS: OnceLock<Vec<LivingRoom>> = OnceLock::new();
    &CUTS.get_or_init(|| {
        let mut world = LivingRoom::new().unwrap();
        let mut cuts = vec![world.clone()];
        for _ in 0..6 {
            world.advance().unwrap();
            world.validate().unwrap();
            cuts.push(world.clone());
        }
        cuts
    })[usize::from(tick)]
}

impl Snapshot for Supply {
    const PROFILE: &'static str = "blockloom/bridge/1";
    type Action = Step;

    fn validate(&self, _: Point, _: Option<&Self>) -> Result<()> {
        if self.supply.tick() > 6
            || &self.supply != calendar(self.supply.tick())
            || self.broken
            || self.coins != 0
            || self.cart != -3
            || self.route != "Waiting"
            || !matches!(self.player, -2 | -3)
        {
            return Err("Unexpected supply state".into());
        }
        Ok(())
    }

    fn pending_steps(&self) -> u8 {
        self.supply.pending_steps()
    }

    fn can_retire(&self) -> Result<()> {
        self.supply.can_retire()
    }

    fn landing(&self) -> Result<()> {
        (self.player == -2)
            .then_some(())
            .ok_or_else(|| "Blocked".into())
    }

    fn advance(&mut self, step: Step, _: Event) -> Result<()> {
        match step {
            Step::Advance => self.supply.advance()?,
            Step::Left => self.player -= 1,
            Step::Right => self.player += 1,
        }
        Ok(())
    }
}

type SupplyBook = Book<Supply>;
type Player = Session<Supply>;

fn size(value: &impl Serialize) -> u64 {
    serde_json::to_vec(value).unwrap().len() as u64
}

#[test]
fn pending_reserve_covers_every_living_step_and_a_wider_turn() {
    assert_eq!(disk::LIMIT, CAP);
    let mut deltas = vec![];
    for tick in 1..=6 {
        let delta = size(calendar(tick)) as i64 - size(calendar(tick - 1)) as i64;
        assert!(delta < disk::STEP as i64);
        deltas.push(delta);
    }
    println!("Living step byte changes {deltas:?}, plus at most one turn digit");
}

#[test]
fn pending_reserve_counts_live_heads_once_and_keeps_saved_turns_inert() {
    let mut book = seed("test");
    let reserve = |book: &SupplyBook| disk::reserve(book).unwrap();
    assert_eq!(reserve(&book), 2 * disk::TRIP + PENDING / 2);
    mark(&mut book, 0, 0);
    mark(&mut book, 1, 0);
    assert_eq!(reserve(&book), 2 * disk::TRIP + PENDING / 2);
    bind(&mut book, 0);
    assert_eq!(reserve(&book), 2 * disk::TRIP + PENDING);
    let request = depart(&book);
    step(&mut book, Change::Travel(request), Access::Import);
    assert_eq!(reserve(&book), disk::TRIP + PENDING);
    for action in [Cancel, Acknowledge] {
        step(&mut book, Change::Travel(action), Access::Import);
    }
    for _ in 0..4 {
        step(&mut book, Change::Play(Step::Advance), Access::Import);
    }
    assert_eq!(reserve(&book), 2 * disk::TRIP + PENDING / 2);
    let request = depart(&book);
    step(&mut book, Change::Travel(request), Access::Import);
    assert_eq!(reserve(&book), PENDING / 2);
    book.validate().unwrap();
}

fn room(project: &str) -> Supply {
    Supply {
        project: project.into(),
        supply: LivingRoom::new().unwrap(),
        player: -2,
        broken: false,
        cart: -3,
        route: "Waiting".into(),
        coins: 0,
    }
}

fn seed(project: &str) -> SupplyBook {
    let root = tempfile::tempdir().unwrap();
    let mut book = Player::create(&root.path().join("seed"), "Depot", room(project))
        .unwrap()
        .book;
    for _ in 0..2 {
        step(&mut book, Change::Play(Step::Advance), Access::Import);
    }
    book
}

// Build the prefix with the real reducer. Avoid writing every growing prefix back to disk.
fn step(book: &mut SupplyBook, action: Change<Step>, grant: Access) {
    let receipt = Sha256::digest(serde_json::to_vec(&(&book.ticket, &action)).unwrap());
    book.ticket.revision += 1;
    book.apply(action, grant, book.ticket.revision).unwrap();
    book.last_request = Some(receipt.into());
}

fn mark(book: &mut SupplyBook, index: usize, extra: u64) {
    if index != 0 {
        step(book, Change::Play(Step::Left), Access::Import);
        step(book, Change::Play(Step::Right), Access::Import);
    }
    // Both grants are legal and differ by exactly two bytes in a recording.
    let access = if index as u64 <= extra / 2 {
        Access::Import
    } else {
        Access::Read
    };
    step(book, Change::Save, access);
}

fn bind(book: &mut SupplyBook, extra: u64) {
    let source = book.branches[0].checkpoints[0].record.unwrap();
    let name = if extra.is_multiple_of(2) { "A" } else { "AA" };
    step(
        book,
        Change::Fork {
            from: source.point,
            name: name.into(),
        },
        Access::Import,
    );
    step(book, Change::Import(source), Access::Import);
    step(book, Change::Travel(Bind), Access::Import);
}

fn depart(book: &SupplyBook) -> Transfer {
    let other = if book.selected == ROOT { CHILD } else { ROOT };
    Depart {
        from: book.point(book.selected).unwrap(),
        to: book.point(other).unwrap(),
    }
}

fn trip(book: &SupplyBook) -> [Transfer; 4] {
    [depart(book), Ready, Activate, Acknowledge]
}

fn ride(book: &mut SupplyBook) {
    for transfer in trip(book) {
        step(book, Change::Travel(transfer), Access::Import);
    }
}

fn open(dir: &Path) -> Player {
    let mut game = Player::open(dir).unwrap();
    game.enable_travel(true);
    game.set_access(Access::Import);
    assert!(!game.controlled() && !game.ready() && !game.spendable());
    game
}

fn travel(game: &mut Player, transfer: Transfer) {
    assert_eq!(
        game.commit(&game.ticket(), Change::Travel(transfer)),
        Ok(Outcome::Applied)
    );
}

#[derive(Clone, Copy, Debug)]
enum Probe {
    Mark,
    Departure,
    SettledDeparture,
}

impl Probe {
    fn command(self, book: &SupplyBook) -> Change<Step> {
        match self {
            Self::Mark => Change::Save,
            Self::Departure | Self::SettledDeparture => Change::Travel(depart(book)),
        }
    }

    fn endpoints(self, book: &mut SupplyBook, extra: u64) {
        bind(book, extra);
        if matches!(self, Self::SettledDeparture) {
            for _ in 0..2 {
                while book.live(book.selected).unwrap().state.pending_steps() > 0 {
                    step(book, Change::Play(Step::Advance), Access::Import);
                }
                ride(book);
            }
        }
    }

    fn prefix(self, project: &str, target: u64, warmup: u64) -> SupplyBook {
        // First count the exact serialized growth, including decimal request hash bytes.
        let mut estimate = seed(project);
        let mut actual: SupplyBook = disk::copy(&estimate).unwrap();
        let mut total = 0;
        while total < CAP - 24_000 {
            let cuts = estimate.branches[0].checkpoints.len();
            mark(&mut estimate, cuts, 0);
            total += size(estimate.branches[0].checkpoints.last().unwrap()) + 1;
        }
        let cuts = &estimate.branches[0].checkpoints;
        let n = cuts.len();
        let mark_size = match self {
            Self::Mark => size(cuts.last().unwrap()),
            Self::Departure | Self::SettledDeparture => 0,
        };
        self.endpoints(&mut estimate, 0);
        let changing = |b: &SupplyBook| size(&(&b.ticket, &b.last_request, &b.custody, b.selected));
        let fixed = size(&estimate) + CHECKSUM - changing(&estimate);
        let mut journeys = 0;
        while fixed + changing(&estimate) + mark_size + 2000 + warmup * 220 < target {
            ride(&mut estimate);
            ride(&mut estimate);
            journeys += 2;
        }
        if warmup != 0 {
            step(&mut estimate, Change::Travel(Acknowledge), Access::Import);
            for _ in 0..warmup {
                ride(&mut estimate);
            }
        }
        step(&mut estimate, Change::Travel(Acknowledge), Access::Import);
        let command = self.command(&estimate);
        step(&mut estimate, command, Access::Import);
        let extra = target - size(&estimate) - CHECKSUM;
        assert!(extra / 2 < n as u64);
        drop(estimate);

        // Reissue the legal sequence with the chosen names and grants. No file is edited to fit.
        for i in 0..n {
            mark(&mut actual, i, extra);
        }
        self.endpoints(&mut actual, extra);
        for _ in 0..journeys {
            ride(&mut actual);
        }
        let initial = size(&actual) + CHECKSUM;
        println!(
            "{self:?} candidate {target} bytes, {n} full pending cuts, {} trips, seed {initial}",
            journeys + warmup
        );
        actual
    }

    fn prepare(self, dir: &Path, project: &str, target: u64) {
        // Bootstrap below the ordinary reserve. Cross it with real on-disk departures.
        let ceiling = match self {
            Self::SettledDeparture => CAP - 2 * disk::TRIP,
            _ => NORMAL,
        };
        let warmup = if !matches!(self, Self::Mark) && target > ceiling {
            4
        } else {
            0
        };
        let actual = self.prefix(project, target, warmup);
        assert!(size(&actual) + CHECKSUM <= ceiling);
        drop(disk::Store::create(dir, &actual, &|| true).unwrap());
        drop(actual);
        if warmup != 0 {
            let mut game = open(dir);
            travel(&mut game, Acknowledge);
            for _ in 0..warmup {
                for action in trip(&game.book) {
                    travel(&mut game, action);
                }
            }
        }
    }
}

fn heads(dir: &Path) -> Vec<u8> {
    fs::read(dir.join("heads")).unwrap()
}

// An independent v1 writer for read-only boundary inputs, including an oversized file.
fn legacy(candidate: &SupplyBook, target: u64) -> tempfile::TempDir {
    use std::io::Write;

    candidate.validate().unwrap();
    let root = scratch();
    let body = serde_json::to_vec(candidate).unwrap();
    assert_eq!(body.len() as u64 + CHECKSUM, target);
    let create = |name: &str| fs::File::create_new(root.path().join(name)).unwrap();
    create("family")
        .write_all(candidate.ticket.family.as_bytes())
        .unwrap();
    let mut file = create("heads");
    file.write_all(&Sha256::digest(&body)).unwrap();
    file.write_all(&body).unwrap();
    file.sync_all().unwrap();
    root
}

fn read_boundary(candidate: &SupplyBook, target: u64) {
    let root = legacy(candidate, target);
    let dir = root.path();
    let before = heads(dir);
    for _ in 0..2 {
        if target <= CAP {
            assert!(open(dir).book == *candidate);
        } else {
            let error = Player::open(dir).err().unwrap();
            assert!(error.contains("Invalid checkpoint"), "{error}");
            assert!(Player::create(dir, "New", room("test")).is_err());
        }
        assert!(heads(dir) == before);
        assert_eq!(fs::read_dir(dir).unwrap().count(), 2);
    }
    println!(
        "{target} bytes read twice, admitted {}, no rewrite",
        target <= CAP
    );
}

fn projected(game: &Player, probe: Probe, target: u64) {
    let mut candidate: SupplyBook = disk::copy(&game.book).unwrap();
    let change = probe.command(&candidate);
    step(&mut candidate, change, Access::Import);
    candidate.validate().unwrap();
    assert_eq!(size(&candidate) + CHECKSUM, target);
    if target > CAP {
        assert!(disk::encode(&candidate).unwrap_err().contains("8 MiB"));
    } else {
        assert_eq!(disk::encode(&candidate).unwrap().len() as u64, target);
    }
    if target >= CAP - 1 {
        read_boundary(&candidate, target);
    }
}

#[test]
#[ignore = "writes full 8 MiB families"]
fn actual_cap_and_history_reserve_at_single_byte_edges() {
    for threshold in [NORMAL, CAP] {
        for target in [threshold - 1, threshold, threshold + 1] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join("family");
            Probe::Mark.prepare(&dir, "test", target);
            let mut game = open(&dir);
            travel(&mut game, Acknowledge);
            projected(&game, Probe::Mark, target);
            let before = heads(&dir);
            let ticket = game.ticket();
            let result = game.commit(&ticket, Change::Save);
            if target <= NORMAL {
                assert_eq!(result, Ok(Outcome::Applied));
                assert_eq!(heads(&dir).len() as u64, target);
            } else {
                let why = result.unwrap_err();
                assert!(
                    why.contains(if target > CAP { "8 MiB" } else { "reserve" }),
                    "{why}"
                );
                assert_eq!(game.ticket(), ticket);
                assert!(heads(&dir) == before);
                assert!(game.controlled() && game.spendable());
            }
            drop(game);
            let mut verified = open(&dir);
            assert_eq!(
                verified.active().checkpoints.len(),
                usize::from(target <= NORMAL)
            );
            travel(&mut verified, Acknowledge);
            assert!(verified.spendable());
        }
    }
}

fn deliver(game: &mut Player) {
    for (tick, stock) in [(3, 2), (4, 2), (5, 2), (6, 5)] {
        assert_eq!(
            game.commit(&game.ticket(), Change::Play(Step::Advance)),
            Ok(Outcome::Applied)
        );
        let world = &game.head().state.supply;
        assert_eq!((world.tick(), world.stock()), (tick, stock));
    }
}

#[test]
#[ignore = "writes full 8 MiB families"]
fn actual_final_departure_with_only_the_trip_reserve() {
    let limit = CAP - disk::TRIP;
    for target in [limit - 1, limit, limit + 1] {
        let root = scratch();
        let dir = root.path().join("family");
        Probe::SettledDeparture.prepare(&dir, "test", target);
        let mut game = open(&dir);
        travel(&mut game, Acknowledge);
        projected(&game, Probe::SettledDeparture, target);
        let before = heads(&dir);
        let states = serde_json::to_vec(game.branches()).unwrap();
        let ticket = game.ticket();
        let result = game.commit(&ticket, Change::Travel(depart(&game.book)));
        if target > limit {
            assert!(result.unwrap_err().contains("another trip"));
            assert_eq!(game.ticket(), ticket);
            assert!(heads(&dir) == before);
            assert!(game.controlled() && game.spendable());
            continue;
        }
        assert_eq!(result, Ok(Outcome::Applied));
        assert_eq!(heads(&dir).len() as u64, target);
        assert!(game.custody().holder().is_none() && !game.spendable());
        drop(game);
        let mut game = open(&dir);
        travel(&mut game, Ready);
        drop(game);
        let mut game = open(&dir);
        assert!(!game.ready());
        travel(&mut game, Ready);
        travel(&mut game, if target == limit { Activate } else { Cancel });
        assert!(!game.controlled() && !game.spendable());
        drop(game);
        let mut game = open(&dir);
        travel(&mut game, Acknowledge);
        assert!(game.controlled() && game.spendable());
        let expected = if target == limit { ROOT } else { CHILD };
        assert_eq!(game.custody().holder(), Some(expected));
        travel(&mut game, Spend);
        let receipt = game.custody().spent_at().unwrap();
        assert_eq!(receipt.point.branch, expected);
        drop(game);
        for _ in 0..2 {
            let mut game = open(&dir);
            travel(&mut game, Acknowledge);
            assert_eq!(game.custody().spent_at(), Some(receipt));
            assert!(game.controlled() && !game.spendable());
            let ticket = game.ticket();
            assert!(game.commit(&ticket, Change::Travel(Spend)).is_err());
            assert!(
                game.commit(&ticket, Change::Travel(depart(&game.book)))
                    .is_err()
            );
            assert_eq!(game.ticket(), ticket);
            assert_eq!(serde_json::to_vec(game.branches()).unwrap(), states);
            assert!(heads(&dir).len() as u64 <= CAP);
        }
    }
}

#[test]
#[ignore = "writes a full 8 MiB v1 family"]
fn actual_legacy_trip_finishes_with_only_the_original_1_kib_reserved() {
    let target = CAP - 1024;
    let mut book = Probe::Departure.prefix("test", target, 0);
    step(&mut book, Change::Travel(Acknowledge), Access::Import);
    let request = depart(&book);
    step(&mut book, Change::Travel(request), Access::Import);
    let dir = legacy(&book, target);
    let before = heads(dir.path());
    assert!(open(dir.path()).book == book);
    assert!(heads(dir.path()) == before);
    for operation in [Ready, Ready, Activate, Acknowledge, Acknowledge, Spend] {
        let mut game = open(dir.path());
        if operation == Activate {
            travel(&mut game, Ready);
        } else if operation == Spend {
            travel(&mut game, Acknowledge);
        }
        travel(&mut game, operation);
    }
    let mut game = open(dir.path());
    travel(&mut game, Acknowledge);
    assert!(game.controlled() && !game.spendable());
    assert_eq!(game.custody().holder(), Some(ROOT));
    deliver(&mut game);
    assert_eq!(game.head().state.supply.stock(), 5);
    assert!(heads(dir.path()).len() as u64 <= CAP);
}

#[test]
#[ignore = "writes a full 8 MiB family"]
fn actual_pending_visit_and_voluntary_cancellations_are_charged() {
    let mut old = Probe::Departure.prefix("test", CAP - 1324, 0);
    for _ in 0..4 {
        step(&mut old, Change::Play(Step::Advance), Access::Import);
    }
    let bytes = size(&old) + CHECKSUM;
    assert!(bytes <= CAP - 1024);
    let dir = legacy(&old, bytes);
    let mut game = open(dir.path());
    travel(&mut game, Acknowledge);
    for landing in [Cancel, Activate] {
        let request = depart(&game.book);
        travel(&mut game, request);
        let bytes = heads(dir.path()).len() as u64;
        assert!(bytes > CAP - PENDING / 2 - disk::TRIP && bytes <= CAP - PENDING / 2);
        travel(&mut game, Ready);
        travel(&mut game, landing);
        travel(&mut game, Acknowledge);
    }
    assert_eq!(game.custody().holder(), Some(ROOT));
    deliver(&mut game);
    assert!(
        game.branches()
            .iter()
            .all(|b| b.head().unwrap().state.supply.stock() == 5)
    );

    // Repeated fresh requests consume retained trip records until departure itself refuses.
    for cancelled in 0..10 {
        let before = heads(dir.path());
        let ticket = game.ticket();
        let request = depart(&game.book);
        if let Err(error) = game.commit(&ticket, Change::Travel(request)) {
            assert!(error.contains("another trip"), "{error}");
            assert!(cancelled >= 2);
            assert_eq!(game.ticket(), ticket);
            assert!(heads(dir.path()) == before);
            assert!(game.controlled() && game.spendable());
            drop(game);
            let mut reopened = open(dir.path());
            travel(&mut reopened, Acknowledge);
            travel(&mut reopened, Spend);
            assert!(reopened.controlled() && !reopened.spendable());
            assert_eq!(reopened.custody().holder(), Some(ROOT));
            println!(
                "{cancelled} fresh cancels after settlement, refused before departure at {} bytes",
                before.len()
            );
            return;
        }
        assert!(heads(dir.path()).len() as u64 <= CAP - disk::TRIP);
        travel(&mut game, Cancel);
        travel(&mut game, Acknowledge);
        assert!(heads(dir.path()).len() > before.len());
    }
    panic!("cancellations reused the same reservation");
}

#[test]
#[ignore = "writes full 8 MiB families"]
fn actual_departure_reserve_at_single_byte_edges() {
    for target in [DEPARTURE - 1, DEPARTURE, DEPARTURE + 1] {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("family");
        Probe::Departure.prepare(&dir, "test", target);
        let mut game = open(&dir);
        travel(&mut game, Acknowledge);
        projected(&game, Probe::Departure, target);
        let before = heads(&dir);
        let ticket = game.ticket();
        let result = game.commit(&ticket, Change::Travel(depart(&game.book)));
        if target > DEPARTURE {
            assert!(result.unwrap_err().contains("another trip"));
            assert_eq!(game.ticket(), ticket);
            assert!(heads(&dir) == before);
            assert!(game.controlled() && game.spendable());
            assert_eq!(game.custody().holder(), Some(CHILD));
            // The refusal leaves a usable actor. Settlement releases enough room to retry.
            deliver(&mut game);
            let transfer = depart(&game.book);
            travel(&mut game, transfer);
            travel(&mut game, Cancel);
            travel(&mut game, Acknowledge);
            assert!(game.spendable());
            continue;
        }
        assert_eq!(result, Ok(Outcome::Applied));
        assert_eq!(heads(&dir).len() as u64, target);
        assert!(!game.controlled() && !game.spendable());
        assert_eq!(game.custody().holder(), None);
        let marks = serde_json::to_vec(&game.branches()[0].checkpoints).unwrap();
        let note = game.observation().unwrap();
        for action in [Ready, Activate, Acknowledge, Spend] {
            travel(&mut game, action);
        }
        assert_eq!(game.custody().holder(), Some(ROOT));
        assert_eq!(game.branches()[1].head().unwrap().state.supply.tick(), 2);
        deliver(&mut game);
        for action in trip(&game.book) {
            travel(&mut game, action);
        }
        assert_eq!(game.custody().holder(), Some(CHILD));
        deliver(&mut game);
        drop(game);
        let mut game = open(&dir);
        travel(&mut game, Acknowledge);
        assert!(game.controlled() && !game.spendable());
        assert_eq!(game.observation(), Some(note));
        assert_eq!(&game.inspect(note.source).unwrap().supply, calendar(2));
        assert_eq!(
            serde_json::to_vec(&game.branches()[0].checkpoints).unwrap(),
            marks
        );
        assert!(
            game.branches()
                .iter()
                .all(|b| b.head().unwrap().state.supply.stock() == 5)
        );
        println!(
            "Both depots settled, return trip and re-ACK at {} bytes",
            heads(&dir).len()
        );
    }
}
