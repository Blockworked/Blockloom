//! Loom owns admission and the socket. The host orders edits against the cell
//! each player saw. Guests render the same seed and catch up from a cursor.
use super::*;

use std::collections::{BTreeMap, VecDeque};

pub(super) type Pose = [f64; 7];
type Edit = (i32, i32, i32, u16, u16, u32, u64);
type Line = (u32, usize, String);
pub(super) type Ships = Vec<(u64, Pose)>;

type Delta = [i32; 5];
type Steering = (u32, u8, [f32; 3], bool);

// Keep only the last write per cell, including air. Cursors can skip superseded writes.
#[derive(Default)]
pub(super) struct History {
    serial: usize,
    ordered: BTreeMap<usize, Delta>,
    by_cell: BTreeMap<[i32; 4], usize>,
}
impl History {
    pub(super) fn set(&mut self, delta: Delta) {
        let [body, x, y, z, _] = delta;
        if let Some(old) = self.by_cell.insert([body, x, y, z], self.serial) {
            self.ordered.remove(&old);
        }
        self.ordered.insert(self.serial, delta);
        self.serial += 1;
    }
    pub(super) fn retire(&mut self, id: i32) {
        self.by_cell.retain(|cell, index| {
            if cell[0] != id {
                return true;
            }
            self.ordered.remove(index);
            false
        });
    }
    pub(super) fn read(&self, from: usize) -> (usize, Vec<Delta>) {
        let mut entries = self.ordered.range(from..);
        let cells = entries.by_ref().take(192).map(|(_, v)| *v).collect();
        (entries.next().map_or(self.serial, |(&n, _)| n), cells)
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Packet {
    Save,
    Roster {
        seats: [Option<String>; 4],
    },
    Visit {
        player: usize,
        pose: Pose,
        cursor: usize,
        edit: Option<Edit>,
        steer: Steering,
        say: String,
        fire: usize,
    },
    Valley {
        poses: [Option<Pose>; 4],
        ships: Ships,
        hour: f64,
        fires: u8,
        from: usize,
        to: usize,
        cells: Vec<Delta>,
        helms: [(u32, u8); 4],
        receipts: [(u32, bool); 4],
        chat: Vec<Line>,
    },
}

#[derive(Default)]
struct Bridge {
    seat: Option<usize>,
    incoming: VecDeque<Packet>,
    outgoing: String,
    initial: String,
    snapshot: String,
}
thread_local! {
    static LINK: RefCell<Bridge> = RefCell::default();
    pub(super) static OTHERS: Cell<[Option<Pose>;4]> = const { Cell::new([None;4]) };
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use blockloom_engine::wasm_bindgen;
    use blockloom_plugin_sdk::serde_json;
    #[wasm_bindgen::prelude::wasm_bindgen(wasm_bindgen = blockloom_engine::wasm_bindgen)]
    pub fn cairnlight_room_v2(seat: usize, initial: &str) {
        if seat < 4 {
            LINK.set(Bridge {
                seat: Some(seat),
                initial: initial.into(),
                ..Bridge::default()
            });
        }
    }

    #[wasm_bindgen::prelude::wasm_bindgen(wasm_bindgen = blockloom_engine::wasm_bindgen)]
    pub fn cairnlight_receive(data: &str) {
        if data.len() <= 49152
            && let Ok(packet) = serde_json::from_str(data)
        {
            LINK.with_borrow_mut(|link| {
                if link.incoming.len() >= 128 {
                    // Keep the latest roster. Edits are resent until acknowledged.
                    link.incoming.retain(|p| matches!(p, Packet::Roster { .. }));
                    if link.incoming.len() >= 128 {
                        link.incoming.pop_front();
                    }
                }
                link.incoming.push_back(packet);
            });
        }
    }

    #[wasm_bindgen::prelude::wasm_bindgen(wasm_bindgen = blockloom_engine::wasm_bindgen)]
    pub fn cairnlight_snapshot() -> String {
        LINK.with_borrow_mut(|b| std::mem::take(&mut b.snapshot))
    }
    #[wasm_bindgen::prelude::wasm_bindgen(wasm_bindgen = blockloom_engine::wasm_bindgen)]
    pub fn cairnlight_send() -> String {
        LINK.with_borrow_mut(|b| std::mem::take(&mut b.outgoing))
    }
}

#[derive(Default)]
pub(super) struct Room {
    seat: usize,
    connections: [Option<String>; 4],
    poses: [Option<Pose>; 4],
    cursors: [usize; 4],
    receipts: [(u32, bool); 4],
    sequence: u32,
    pending: Option<(Edit, Vec<Stack>)>,
    say: String,
    fire: usize,
    lines: VecDeque<Line>,
    last_line: u32,
    targets: Option<Ships>,
    turn: usize,
    history: History,
    shapes: fleet::Shapes,
    helms: [(u32, u8); 4],
    lease: [f32; 4],
    pub steer: Steering,
    pub save_now: bool,
}

impl Room {
    pub fn initial() -> Result<Option<crate::Value>, Error> {
        let initial = LINK.with_borrow_mut(|b| std::mem::take(&mut b.initial));
        if initial.is_empty() {
            return Ok(None);
        }
        blockloom_plugin_sdk::serde_json::from_str(&initial)
            .map(Some)
            .map_err(|_| Error::new("Unreadable room save: restore a backup"))
    }
    pub fn checkpoint(value: crate::Value) {
        LINK.with_borrow_mut(|b| b.snapshot = value.to_string());
    }
    pub fn join() -> Option<Self> {
        LINK.with_borrow(|b| {
            b.seat.map(|seat| Self {
                seat,
                ..Self::default()
            })
        })
    }
    pub fn spawn_offset(&self) -> f32 {
        [0., 2., -2., -4.][self.seat]
    }
    pub fn clear_of_players(&self, center: [f64; 3]) -> bool {
        self.poses.iter().flatten().all(|other| {
            (0..3).any(|k| (center[k] - other[k]).abs() >= [0.86, 0.5 + other[5] * 0.5, 0.86][k])
        })
    }
    pub fn guest(&self) -> bool {
        self.seat != 0
    }
    pub fn waiting(&self) -> bool {
        self.pending.is_some()
    }
    pub fn request(
        &mut self,
        body: u64,
        [x, y, z]: [i32; 3],
        old: u16,
        item: u16,
        bag: Vec<Stack>,
    ) {
        if self.pending.is_none() {
            self.sequence += 1;
            self.pending = Some(((x, y, z, old, item, self.sequence, body), bag));
        }
    }
    pub fn speak(&mut self, text: &str) {
        self.say = text.chars().filter(|c| !c.is_control()).take(68).collect();
    }
    pub fn light(&mut self, tower: usize) {
        self.fire = tower + 1;
    }

    fn line(&mut self, game: &mut Game, seat: usize, text: String) {
        if text.is_empty() {
            return;
        }
        self.last_line += 1;
        game.tell(format!("P{}  {text}", seat + 1));
        if self.lines.len() == 8 {
            self.lines.pop_front();
        }
        self.lines.push_back((self.last_line, seat, text));
    }
    fn receive(&mut self, packet: Packet, game: &mut Game, w: &mut World, actor: &str) {
        match packet {
            Packet::Save => self.save_now = true,
            Packet::Roster { seats } => {
                for i in 0..4 {
                    if self.connections[i] != seats[i] {
                        self.helms[i] = (0, 0);
                        game.fleet.release(i);
                        self.cursors[i] = 0;
                        self.poses[i] = None;
                        self.receipts[i] = (0, false);
                    }
                }
                self.connections = seats;
            }
            Packet::Visit {
                player,
                pose,
                cursor,
                edit,
                steer: (seq, ship, wish, fast),
                say,
                fire,
            } if !self.guest() && (2..=4).contains(&player) => {
                let i = player - 1;
                if self.connections[i].is_none() {
                    return;
                }
                self.poses[i] = Some(pose);
                self.cursors[i] = cursor;
                self.lease[i] = 1.5;
                if seq != self.helms[i].0 {
                    game.fleet.release(i);
                    self.helms[i] = (seq, ship);
                }
                if self.helms[i].1 != 0
                    && (self.helms[i].1 != ship
                        || !game.fleet.steer(&mut game.slot, i, ship, pose, wish, fast))
                {
                    game.fleet.release(i);
                    self.helms[i].1 = 0;
                }
                if let Some(edit) = edit
                    && edit.5 > self.receipts[i].0
                {
                    self.receipts[i] = (edit.5, self.apply(game, w, pose, edit));
                }
                if (1..=3).contains(&fire) {
                    game.light_tower(w, actor, fire - 1, [pose[0], pose[1], pose[2]]);
                }
                self.line(game, i, say);
            }
            Packet::Valley {
                mut poses,
                ships,
                hour,
                fires,
                from,
                to,
                helms,
                cells,
                receipts,
                chat,
            } if self.guest() => {
                poses[self.seat] = None;
                self.poses = poses;
                if helms[self.seat].0 == self.steer.0
                    && self.steer.1 != 0
                    && helms[self.seat].1 != self.steer.1
                    && game.fleet.pilot.is_some()
                {
                    game.fleet.pilot = None;
                    game.warn("Helm unavailable. Check the pilot and balloon.");
                }
                game.slot.hour = hour;
                game.slot.fires = [0, 1, 2].map(|k| fires & (1 << k) != 0);
                let cursor = &mut self.cursors[self.seat];
                let mut changes = BTreeMap::<u64, BTreeMap<[i32; 3], u16>>::new();
                if from <= *cursor && to > *cursor {
                    for [body, x, y, z, b] in cells {
                        if body == 0 {
                            w.grid.set([x, y, z], b as u16);
                        } else {
                            changes
                                .entry(body as u64)
                                .or_default()
                                .insert([x, y, z], b as u16);
                        }
                    }
                    *cursor = to;
                }
                game.fleet.patch(w, &ships, changes);
                self.targets = Some(ships);
                let (number, accepted) = receipts[self.seat];
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|(edit, _)| edit.5 == number)
                {
                    let (_, bag) = self.pending.take().unwrap();
                    if accepted {
                        if game.slot.bag != bag {
                            self.save_now = true;
                        }
                        game.slot.bag = bag;
                        game.redraw = true;
                    } else {
                        game.warn("Block changed. Try again.");
                    }
                }
                for (id, i, text) in chat {
                    if id > self.last_line {
                        self.last_line = id;
                        game.tell(format!("P{}  {text}", i + 1));
                    }
                }
            }
            _ => {}
        }
    }
    fn apply(
        &self,
        game: &mut Game,
        w: &mut World,
        p: Pose,
        (x, y, z, before, item, _, body): Edit,
    ) -> bool {
        if body != 0 {
            return game
                .fleet
                .edit_remote(w, body, [x, y, z], before, item, p, &self.poses);
        }

        let at = [x, y, z];
        let center = [0, 1, 2].map(|k| at[k] as f64 + w.origin[k] as f64 + 0.5);
        if !w.grid.contains(at)
            || item > 28
            || before > 32
            || (0..3).map(|k| (center[k] - p[k]).powi(2)).sum::<f64>() > 12. * 12.
            || w.grid.get(at) != before
            || before == item
        {
            return false;
        }
        if item != 0 {
            if !matches!(before, 0 | 28..=32)
                || !game.fleet.clear_of_ships(
                    [0, 1, 2].map(|k| (center[k] - game.slot.shift[k] as f64) as f32),
                )
            {
                return false;
            }
            if !self.clear_of_players(center) {
                return false;
            }
        }
        if item == 0 && fleet::solid(before) {
            return game.fleet.dig(w, at) == Ok(true);
        }
        if !w.grid.set(at, item) {
            return false;
        }
        w.touch(at, at);
        true
    }

    fn packet(&mut self, game: &Game, w: &mut World) -> String {
        if self.guest() {
            let pilot = game.fleet.pilot.map_or(0, |i| 1 + i as u8);
            if pilot != self.steer.1 {
                self.steer.0 += 1;
                self.steer.1 = pilot;
            }
            return json!({"type":"visit","steer":self.steer,"pose":self.poses[self.seat],"cursor":self.cursors[self.seat],
                "say":std::mem::take(&mut self.say),"fire":std::mem::take(&mut self.fire),
                "edit":self.pending.as_ref().map(|p|p.0)}).to_string();
        }
        if let Some(edits) = &mut w.sync.valley {
            for [x, y, z, b] in edits.drain(..) {
                self.history.set([0, x, y, z, b]);
            }
        }
        game.fleet.changes(w, &mut self.shapes, &mut self.history);
        // Rotate between outstanding cursors, so a late joiner cannot stall a current guest.
        let mut from = self.history.serial;
        for _ in 1..4 {
            self.turn = self.turn % 3 + 1;
            if self.poses[self.turn].is_some() && self.cursors[self.turn] < self.history.serial {
                from = self.cursors[self.turn];
                break;
            }
        }
        let (to, cells) = self.history.read(from);
        let fires = game
            .slot
            .fires
            .iter()
            .enumerate()
            .fold(0, |m, (i, on)| m | ((*on as u8) << i));
        json!({"type":"valley","poses":self.poses,"ships":game.fleet.broadcast(),"hour":game.slot.hour,
            "fires":fires,"from":from,"to":to,"cells":cells,"helms":self.helms,
            "receipts":self.receipts,"chat":self.lines}).to_string()
    }
}

impl Game {
    pub(super) fn guest(&self) -> bool {
        self.room.as_ref().is_some_and(Room::guest)
    }
    pub(super) fn waiting(&self) -> bool {
        self.room.as_ref().is_some_and(Room::waiting)
    }
    pub(super) fn exchange(&mut self, w: &mut World, actor: &str, s: &Sensors, dt: f32) {
        let Some(mut room) = self.room.take() else {
            OTHERS.set([None; 4]);
            return;
        };
        LINK.with_borrow_mut(|b| {
            for packet in b.incoming.drain(..) {
                if !room.guest() && matches!(packet, Packet::Roster { .. }) {
                    b.outgoing.clear();
                }
                room.receive(packet, self, w, actor);
            }
            if room.guest() {
                if let Some(ships) = &room.targets {
                    self.fleet.follow(w, &mut self.slot, ships, dt);
                }
            } else {
                for i in 1..4 {
                    room.lease[i] -= dt;
                    if room.lease[i] <= 0. {
                        self.fleet.release(i);
                        room.helms[i].1 = 0;
                    }
                }
                let say = std::mem::take(&mut room.say);
                room.line(self, 0, say);
            }
            let [x, y, z] = self.slot.absolute();
            let [dx, dy, dz] = s.camera.forward;
            room.poses[room.seat] = Some([
                x,
                y,
                z,
                (-dx).atan2(-dz) as f64,
                dy.clamp(-1., 1.).asin() as f64,
                self.motion.height() as f64,
                u8::from(self.slot.flying || !self.motion.grounded()) as f64,
            ]);
            if self.screen != Screen::Game || self.fleet.pilot.is_none() {
                room.steer.2 = [0.; 3];
                room.steer.3 = false;
            }
            if b.outgoing.is_empty() {
                b.outgoing = room.packet(self, w);
            }
            let mut others = room.poses;
            others[room.seat] = None;
            for p in others.iter_mut().flatten() {
                for k in 0..3 {
                    p[k] -= self.slot.shift[k] as f64;
                }
            }
            OTHERS.set(others);
        });
        self.room = Some(room);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        World::new(&crate::Settings {
            size: [16384., 3072., 16384.],
            streamed: true,
            preset: "infinite".into(),
            palette_colors: vec!["#336699".into(); 32],
            ..Default::default()
        })
        .unwrap()
    }

    const PLAYER: Pose = [10.5, 90., 10.5, 0., 0., 1.8, 0.];

    #[test]
    fn history_skips_replaced_cells_without_skipping_a_live_write() {
        let mut h = History::default();
        for x in 0..195 {
            h.set([0, x, 3, 7, 5]);
        }
        h.set([0, 2, 3, 7, 0]);
        h.set([4, 0, 3, 7, 1]);
        h.retire(4);
        let (to, batch) = h.read(0);
        assert_eq!((to, batch.len()), (193, 192));
        assert_eq!(
            h.read(to),
            (
                197,
                vec![[0, 193, 3, 7, 5], [0, 194, 3, 7, 5], [0, 2, 3, 7, 0]]
            )
        );
    }

    #[test]
    fn host_serializes_edits_and_forgets_departed_seats() {
        let mut w = world();
        w.sync.valley = Some(Vec::new());
        let mut game = Game::default();
        let mut room = Room::default();
        room.connections[1] = Some("a".into());
        room.connections[2] = Some("b".into());
        let edit = |player, x, item, seq| Packet::Visit {
            player,
            pose: PLAYER,
            cursor: 0,
            edit: Some((x, 90, 10, 0, item, seq, 0)),
            steer: Default::default(),
            say: String::new(),
            fire: 0,
        };
        room.receive(edit(2, 12, 1, 1), &mut game, &mut w, "");
        room.receive(edit(2, 12, 1, 1), &mut game, &mut w, "");
        room.receive(edit(3, 12, 2, 1), &mut game, &mut w, "");
        assert_eq!(room.receipts[1], (1, true));
        assert_eq!(room.receipts[2], (1, false));
        for (i, x) in [10, 100, -10].into_iter().enumerate() {
            room.receive(edit(2, x, 2, i as u32 + 2), &mut game, &mut w, "");
            assert!(!room.receipts[1].1);
        }
        assert_eq!(w.sync.valley.unwrap(), vec![[12, 90, 10, 1]]);
        let mut w = world();
        room.receive(
            Packet::Roster {
                seats: Default::default(),
            },
            &mut game,
            &mut w,
            "",
        );
        room.receive(edit(2, 12, 1, 1), &mut game, &mut w, "");
        assert_eq!(room.receipts[1], (0, false));
        assert!(room.poses[1].is_none());
    }

    #[test]
    fn late_join_replays_water_and_inventory_once_without_skipping_a_gap() {
        let mut w = world();
        let mut game = Game::default();
        let mut guest = Room {
            seat: 1,
            ..Default::default()
        };
        let mut next = game.slot.bag.clone();
        next[0].count -= 1;
        guest.request(0, [12, 90, 10], 0, 1, next.clone());
        let frame = |from, cells: Vec<[i32; 4]>, ack| Packet::Valley {
            poses: [Some(PLAYER); 4],
            ships: vec![],
            helms: Default::default(),
            hour: 11.,
            fires: 5,
            from,
            to: from + cells.len(),
            cells: cells
                .into_iter()
                .map(|[x, y, z, b]| [0, x, y, z, b])
                .collect(),
            receipts: [ack; 4],
            chat: vec![(1, 0, "hello".into())],
        };
        guest.receive(
            frame(1, vec![[13, 90, 10, 31]], (0, false)),
            &mut game,
            &mut w,
            "",
        );
        assert_eq!(guest.cursors[1], 0);
        assert!(guest.waiting());
        for _ in 0..2 {
            guest.receive(
                frame(0, vec![[12, 90, 10, 1], [13, 90, 10, 31]], (1, true)),
                &mut game,
                &mut w,
                "",
            );
        }
        assert!(!guest.waiting());
        assert!(game.slot.bag == next);
        assert_eq!(guest.cursors[1], 2);
        assert_eq!(game.slot.fires, [true, false, true]);
        assert_eq!(game.chat, ["P1  hello"]);
        assert_eq!(w.grid.get([13, 90, 10]), 31);
        guest.request(0, [12, 90, 10], 1, 0, vec![]);
        guest.receive(
            frame(1, vec![[13, 90, 10, 31], [13, 90, 10, 0]], (2, false)),
            &mut game,
            &mut w,
            "",
        );
        assert!(!guest.waiting());
        assert!(game.slot.bag == next);
        assert_eq!(w.grid.get([13, 90, 10]), 0);
        assert_eq!(guest.cursors[1], 3);
    }
}
