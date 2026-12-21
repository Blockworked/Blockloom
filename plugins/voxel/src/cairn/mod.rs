//! Opt-in sandbox for the Cairnlight project.
use crate::{Error, Host, World, decode_checkpoint, json, save_service, serde_json_from};
use blockloom_engine::{
    PendingEffects, SimulationSet,
    bevy::prelude::{App, ButtonInput, FixedUpdate, IntoScheduleConfigs, KeyCode},
    blockloom_core::{
        sense::{self, Sensors},
        sound::SoundBus,
        vm::Effect,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
};
mod blocks;
mod controls;
mod daylight;
mod debug;
mod fleet;
use crate::assembly::BODY_LIMIT;
mod hand;
pub(crate) mod horizon;
mod motion;
use crate::pack;
mod play;
#[cfg(target_arch = "wasm32")]
mod rays;
mod room;
mod ui;
mod view;

pub(crate) fn set_active(active: bool) {
    ACTIVE.set(active);
    if !active {
        controls::show_ghost(None);
        QUEUE.with_borrow_mut(Vec::clear);
    }
}
thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static QUEUE: RefCell<Vec<Effect>> = const { RefCell::new(Vec::new()) };
    static FRAME: Cell<(u32,u32,f32)> = const {Cell::new((0,0,0.))};
    static SCALE: Cell<f32> = const { Cell::new(1.) };
    static WHEEL: Cell<i32> = const { Cell::new(0) };
    static EDIT_KEYS: Cell<(bool,bool,bool)> = const {Cell::new((false,false,false))};
    static SPECIAL: Cell<(bool,bool)> = const {Cell::new((false,false))};
}
fn emit(e: Effect) {
    QUEUE.with_borrow_mut(|v| v.push(e));
}
pub fn install(app: &mut App) {
    horizon::install(app);
    #[cfg(target_arch = "wasm32")]
    app.add_systems(blockloom_engine::bevy::prelude::Update, rays::publish);
    daylight::install(app);
    controls::install(app);
    hand::install(app);
    app.add_systems(FixedUpdate, sample_keys.before(SimulationSet));
    // Apply the player and moving deck in the same simulation step.
    app.add_systems(
        FixedUpdate,
        drain
            .after(blockloom_engine::FixedPluginStep)
            .before(blockloom_engine::apply_common),
    );
    app.add_systems(blockloom_engine::bevy::prelude::Update, viewport);
}
fn viewport(
    world: &mut blockloom_engine::bevy::prelude::World,
    mut scroll: blockloom_engine::bevy::prelude::Local<
        blockloom_engine::bevy::ecs::message::MessageCursor<
            blockloom_engine::bevy::input::mouse::MouseWheel,
        >,
    >,
) {
    if !ACTIVE.get() {
        return;
    }
    use blockloom_engine::bevy::prelude::*;
    if let Some(events) =
        world.get_resource::<Messages<blockloom_engine::bevy::input::mouse::MouseWheel>>()
    {
        let dy: f32 = scroll.read(events).map(|m| m.y).sum();
        if dy.abs() > 0.01 {
            WHEEL.set(dy.signum() as i32);
        }
    }
    if let Some(size) = world
        .query_filtered::<&Camera, With<blockloom_engine::WorldCamera>>()
        .iter(world)
        .find_map(|c| c.logical_viewport_size())
    {
        let dt = world.resource::<Time<Real>>().delta_secs();
        let avg = FRAME.get().2;
        FRAME.set((
            size.x as u32,
            size.y as u32,
            if avg == 0. {
                dt
            } else {
                avg + (dt - avg) * 0.08
            },
        ));
        SCALE.set((size.x / 760.).min(size.y / 620.).clamp(0.48, 1.));
    }
}
fn sample_keys(world: &mut blockloom_engine::bevy::prelude::World) {
    if !ACTIVE.get() {
        return;
    }
    let embedded = world
        .query::<&blockloom_engine::bevy::prelude::Window>()
        .iter(world)
        .next()
        .is_none();
    if let Some(k) = world.get_resource::<ButtonInput<KeyCode>>() {
        EDIT_KEYS.set((
            embedded && k.pressed(KeyCode::Backspace),
            k.pressed(KeyCode::ArrowUp),
            k.pressed(KeyCode::ArrowDown),
        ));
        SPECIAL.set((
            k.pressed(KeyCode::Escape),
            k.pressed(KeyCode::Enter) || k.pressed(KeyCode::NumpadEnter),
        ));
    }
}
fn drain(world: &mut blockloom_engine::bevy::prelude::World) {
    if !ACTIVE.get() {
        return;
    }
    let mut effects = world.resource_mut::<PendingEffects>();
    QUEUE.with_borrow_mut(|v| effects.0.append(v));
}
const HOME: [f32; 3] = [0.5, 55.15, -1.5];
const TOWERS: [(&str, i32, i32, i32, i32); 3] = [
    ("Foxglove", -48, 44, -85, 15),
    ("Kingfisher", 68, 52, -136, 20),
    ("High Bell", -6, 53, -205, 26),
];
// Saves before the game mode bind kept 19 binds; the rest go in `more_binds`.
const LEGACY_BINDS: usize = 19;
const BINDS: [(&str, &str); 20] = [
    ("Forward", "w"),
    ("Back", "s"),
    ("Left", "a"),
    ("Right", "d"),
    ("Jump / rise", "space"),
    ("Sprint", "control"),
    ("Crouch / descend", "shift"),
    ("Inventory", "e"),
    ("Watchfire / helm", "g"),
    ("Wind leap", "f"),
    ("Return home", "r"),
    ("Chat", "t"),
    ("Command", "/"),
    ("Slower", "f1"),
    ("Faster", "f2"),
    ("Mine", "mouse left"),
    ("Place", "mouse right"),
    ("Pick block", "mouse middle"),
    ("Menu", "p"),
    ("Game mode (F3 +)", "f4"),
];
const ITEMS: [&str; 29] = [
    "",
    "stone",
    "dirt",
    "grass",
    "sand",
    "wood",
    "leaves",
    "glow",
    "slate",
    "boards",
    "plaster",
    "brass",
    "clay",
    "verdigris",
    "saffron",
    "moss",
    "bracken",
    "snow",
    "granite",
    "birch",
    "cedar",
    "marble",
    "basalt",
    "indigo",
    "rose",
    "sage",
    "copper",
    "ice",
    "water",
];
// Old saves index into the first seven.
const SPEED: [f32; 12] = [0.25, 0.5, 1., 1.5, 2., 3., 4., 6., 8., 12., 16., 20.];
#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
struct Stack {
    item: u16,
    count: u16,
}
#[derive(Clone, Serialize, Deserialize)]
struct Slot {
    #[serde(default = "daylight::morning")]
    hour: f64,
    #[serde(default)]
    orbit_seconds: f64,
    #[serde(default)]
    orbit_delay: [f64; 3],
    #[serde(default)]
    shift: [i32; 3],
    #[serde(default)]
    moorings: [Option<fleet::Mooring>; 3],
    name: String,
    seed: i64,
    creative: bool,
    bag: Vec<Stack>,
    bar: [u16; 9],
    selected: usize,
    fires: [bool; 3],
    speed: usize,
    position: [f32; 3],
    flying: bool,
}
impl Default for Slot {
    fn default() -> Self {
        let mut bag = vec![Stack::default(); 36];
        for (i, (item, count)) in [(1, 16), (9, 12), (7, 4)].into_iter().enumerate() {
            bag[i] = Stack { item, count };
        }
        Self {
            hour: daylight::MORNING,
            orbit_seconds: 0.,
            orbit_delay: [0.; 3],
            shift: [0; 3],
            moorings: [None; 3],
            name: "Watch valley".into(),
            seed: 15679,
            creative: false,
            bag,
            bar: [1, 9, 7, 3, 5, 8, 10, 11, 6],
            selected: 0,
            fires: [false; 3],
            speed: 2,
            position: HOME,
            flying: false,
        }
    }
}
#[derive(Serialize, Deserialize)]
struct Book {
    worlds: Vec<String>,
    #[serde(default)]
    recent: usize,
    binds: Vec<String>,
    fov: u16,
    volume: u16,
    distance: i32,
    guide: bool,
    crosshair: bool,
    #[serde(default = "yes")]
    preview: bool,
    #[serde(default)]
    noclip: bool,
    // Binds past LEGACY_BINDS, so older builds still read `binds`.
    #[serde(default)]
    more_binds: Vec<String>,
}
fn yes() -> bool {
    true
}
impl Book {
    // Splits the binds so older builds still load this index.
    fn saved(&self) -> crate::Value {
        let mut v = json!(self);
        v["binds"] = json!(self.binds[..LEGACY_BINDS]);
        v["more_binds"] = json!(self.binds[LEGACY_BINDS..]);
        v
    }
    // Rejoins split binds and moves old indexes to Control sprint, Shift crouch.
    fn upgrade(&mut self) -> bool {
        let more = std::mem::take(&mut self.more_binds);
        if self.binds.len() != LEGACY_BINDS {
            return self.binds.len() == BINDS.len() && more.is_empty();
        }
        if more.is_empty() && self.binds[5] == "shift" && self.binds[6] == "control" {
            self.binds.swap(5, 6);
        }
        self.binds.extend(more);
        self.binds.truncate(BINDS.len());
        for (_, key) in &BINDS[self.binds.len()..] {
            self.binds.push((*key).to_owned());
        }
        true
    }
}
impl Default for Book {
    fn default() -> Self {
        Self {
            worlds: vec![],
            recent: 0,
            binds: BINDS.iter().map(|k| k.1.to_owned()).collect(),
            fov: 70,
            volume: 70,
            distance: horizon::DEFAULT_RADIUS,
            guide: true,
            crosshair: true,
            preview: true,
            noclip: false,
            more_binds: vec![],
        }
    }
}
#[derive(Default, Debug, Clone, Copy, Eq, PartialEq)]
enum Screen {
    #[default]
    Title,
    Worlds,
    New,
    Options,
    Keys,
    Pause,
    Game,
    Bag,
    Chat,
}
use Screen::{Bag, Chat, Keys, New, Options, Pause, Title, Worlds};
#[derive(Default)]
pub struct Game {
    room: Option<room::Room>,
    shared_save: Option<crate::Value>,
    initialized: bool,
    entered: bool,
    book: Book,
    active: Option<usize>,
    slot: Slot,
    screen: Screen,
    redraw: bool,
    pub click: Option<usize>,
    prev: HashSet<String>,
    keybind: Option<usize>,
    page: usize,
    category: usize,
    draft: String,
    seed: String,
    mode: bool,
    search: String,
    picked: Option<usize>,
    chat: Vec<String>,
    log: Vec<String>,
    history: usize,
    input: String,
    note: String,
    timeout: f32,
    cooldown: f32,
    jump: f64,
    block_delay: f32,
    hud_clock: f32,
    widgets: Vec<String>,
    bad_save: bool,
    spawn_delay: u8,
    scale: f32,
    autosave: f32,
    tick: f32,
    motion: motion::Motion,
    fleet: fleet::Fleet,
    levels: crate::water::Levels,
    clipped: bool,
    display: debug::Display,
    views: view::Modes,
}
fn text(s: &Sensors, id: &str) -> Option<String> {
    s.ui.get(id).map(|n| n.value.as_text())
}
fn move_to(actor: &str, position: [f32; 3]) {
    emit(Effect::GoTo {
        actor: actor.into(),
        position,
    });
}
fn store(host: &Host, key: &str, data: crate::Value) -> Result<(), Error> {
    save_service(
        host,
        "save.write",
        &json!({"key":key,"text":data.to_string()}),
    )?;
    Ok(())
}
fn load(host: &Host, key: &str) -> Result<Option<crate::Value>, Error> {
    let ans = save_service(host, "save.read", &json!({"key":key,"as":"text"}))?;
    if ans["found"] != true {
        return Ok(None);
    }
    blockloom_plugin_sdk::serde_json::from_str(ans["text"].as_str().unwrap_or(""))
        .map(Some)
        .map_err(|_| Error::new("Invalid save: restore a backup"))
}
fn world_key(i: usize) -> String {
    format!("cairnlight/world_{i}.json")
}
const BOOK: &str = "cairnlight/index.json";
// Only extend saves from the two shipped valley bounds. Preserve all overrides.
fn expand_checkpoint(t: &mut crate::Value, size: [i32; 3]) {
    for old in [128, 512] {
        if size == [16384, crate::worldgen::sky::HEIGHT, 16384]
            && t["settings"]["size"] == json!([16384., old as f64, 16384.])
            && t["grid"]["size"] == json!([16384, old, 16384])
        {
            t["settings"]["size"][1] = json!(size[1] as f32);
            t["grid"]["size"][1] = json!(size[1]);
        }
    }
}
impl Game {
    pub fn save(&self, host: &Host, w: &World) -> Result<(), Error> {
        if !self.initialized || self.bad_save {
            return Ok(());
        }
        if self.room.is_some() {
            if self.active.is_some() {
                room::Room::checkpoint(if self.guest() {
                    json!({"player":self.slot})
                } else {
                    json!({"player":self.slot,"terrain":w.checkpoint()})
                });
            }
            return Ok(());
        }
        if let Some(i) = self.active {
            store(
                host,
                &world_key(i),
                json!({"player":self.slot,"terrain":w.checkpoint()}),
            )?;
        }
        store(host, BOOK, self.book.saved())
    }
    fn enter(&mut self, screen: Screen) {
        for id in self.widgets.drain(..) {
            emit(Effect::DeleteElement { id });
        }
        self.display.cancel();
        self.screen = screen;
        self.redraw = true;
        self.keybind = None;
        self.picked = None;
        self.page = 0;
        self.jump = -10.;
        self.block_delay = 0.24;
        self.search.clear();
        self.category = 0;
        emit(Effect::SetMouseLocked {
            locked: screen == Screen::Game,
        });
    }
    fn terrain(w: &mut World, name: &str) {
        if w.worldgen.highlands() {
            let layer = &mut w.worldgen.layers[0];
            w.settings.noise[0] = w.settings.noise[0].replacen(&layer.name, name, 1);
            layer.name = name.to_string();
        }
    }
    fn read_player(value: &crate::Value) -> Result<Slot, Error> {
        let player: Slot = serde_json_from(value["player"].clone()).map_err(Error::new)?;
        if player.bag.len() != 36
            || player.selected >= 9
            || player.speed >= SPEED.len()
            || player.bag.iter().any(|s| s.item > 28 || s.count > 64)
            || player.bar.iter().any(|i| *i > 28)
        {
            return Err(Error::new("Damaged items: restore a backup"));
        }
        Ok(player)
    }
    fn open_shared(&mut self, host: &Host, w: &mut World, actor: &str) -> Result<(), Error> {
        self.shared_save = room::Room::initial()?;
        let restoring = !self.guest() && self.shared_save.is_some();
        let mut baseline = std::collections::BTreeMap::new();
        if restoring {
            self.book.worlds.push(self.draft.clone());
            baseline.extend(w.grid.edited_cells());
        }
        self.open(host, w, 0, actor)?;
        self.autosave = 10.;
        if self.guest() {
            w.sync.replica = Some(1);
        } else {
            let mut edits = Vec::new();
            if restoring {
                for (p @ [x, y, z], b) in w.grid.edited_cells() {
                    if baseline.remove(&p) != Some(b) {
                        edits.push([x, y, z, i32::from(b)]);
                    }
                }
                for p @ [x, y, z] in baseline.into_keys() {
                    edits.push([x, y, z, i32::from(w.grid.get(p))]);
                }
            }
            w.sync.valley = Some(edits);
            w.settings.tick_budget = w.settings.tick_budget.min(12);
        }
        Ok(())
    }
    fn open(&mut self, host: &Host, w: &mut World, id: usize, actor: &str) -> Result<(), Error> {
        let new = id == self.book.worlds.len();
        let mut saved_ships = Default::default();
        if new {
            let mut seed = self.seed.trim().parse::<i64>().unwrap_or_else(|_| {
                self.seed
                    .bytes()
                    .fold(0i64, |h, b| h.wrapping_mul(31).wrapping_add(b as i64))
            });
            if self.seed.trim().is_empty() {
                seed = 15679 + id as i64 * 7919;
            }
            let name = self.draft.trim();
            let name = if name.is_empty() {
                format!("Valley {}", id + 1)
            } else {
                name.to_string()
            };
            if self
                .book
                .worlds
                .iter()
                .any(|n| n.eq_ignore_ascii_case(&name))
            {
                self.warn("Choose a different world name");
                return Ok(());
            }
            Self::terrain(w, "foothills");
            // The title view already streamed the initial seed.
            if self.entered || seed != w.seed {
                w.generate("infinite", seed).map_err(Error::new)?;
                for line in w.settings.edits.clone() {
                    w.apply_edit(&line).map_err(Error::new)?;
                }
            }
            w.ticks = Default::default();
            w.entities = Default::default();
            self.slot = Slot {
                name: name.clone(),
                seed,
                creative: self.mode,
                ..Default::default()
            };
            if self.guest()
                && let Some(value) = self.shared_save.take()
            {
                let player = Self::read_player(&value)?;
                self.slot.bag = player.bag;
                self.slot.bar = player.bar;
                self.slot.selected = player.selected;
                self.slot.speed = player.speed;
                self.slot.creative = player.creative;
            }
            self.book.worlds.push(name);
        } else {
            let mut value = if self.room.is_some() {
                self.shared_save.take()
            } else {
                load(host, &world_key(id))?
            }
            .ok_or_else(|| Error::new("Missing save: restore a backup"))?;
            let player = Self::read_player(&value)?;
            let t = &mut value["terrain"];
            expand_checkpoint(t, w.grid.size());
            let (mut grid, _, seed, (ticks, entities), ships, _) =
                decode_checkpoint(w, value["terrain"].clone())?;
            saved_ships = ships;
            let generator = value["terrain"]["settings"]["noise"][0]
                .as_str()
                .and_then(|v| v.split_whitespace().nth(1));
            Self::terrain(
                w,
                match generator {
                    Some("foothills") => "foothills",
                    Some("ranges") => "ranges",
                    Some("watershed") => "watershed",
                    _ => "cairnlight",
                },
            );
            grid.resume_after(w.grid.revision());
            w.seed = seed;
            w.grid = grid;
            w.ticks = ticks;
            w.entities = entities;
            w.attach_blocks();
            w.attach_generator();
            w.reset_lod_meshes();
            w.sync.reset();
            w.pending.extend(&w.visible);
            w.partial.clear();
            w.cull_reset = true;
            self.slot = player;
        }
        if let Some(room) = &self.room {
            self.slot.position[0] += room.spawn_offset();
        }
        self.slot.rebase();
        w.shift = self.slot.shift;
        self.fleet.load(w, saved_ships, &self.slot)?;
        self.motion = Default::default();
        self.clipped = false;
        self.display = debug::Display::default();
        self.levels = crate::water::Levels::new(&w.registry);
        self.entered = true;
        self.active = Some(id);
        self.options(w, actor);
        self.book.recent = id;
        self.cooldown = 0.;
        self.chat.clear();
        self.log.clear();
        self.note.clear();
        self.autosave = 60.;
        self.spawn_delay = 18;
        move_to(actor, self.slot.position);
        self.enter(Screen::Game);
        if new {
            self.save(host, w)?;
        }
        Ok(())
    }
    fn warn(&mut self, msg: &str) {
        self.note = msg.into();
        self.timeout = 3.5;
        self.redraw = true;
    }
    fn sound(&self, actor: &str, name: &str, gain: f32) {
        emit(Effect::PlaySound {
            actor: actor.into(),
            sound: format!("assets/audio/{name}.wav"),
            volume: gain * self.book.volume as f32 * 0.01,
            pitch: 1.,
            loop_: false,
            bus: SoundBus::Sfx,
            at: None,
        });
    }
    fn options(&self, w: &mut World, actor: &str) {
        w.settings.distant_chunks = if self.active.is_some() {
            self.book.distance
        } else {
            self.book.distance.min(12)
        };
        emit(Effect::SetCameraFov {
            actor: actor.into(),
            fov: self.book.fov as f32,
        });
    }
    pub fn viewer(&self) -> Option<[f64; 3]> {
        self.active.map(|_| self.slot.position.map(f64::from))
    }
    pub fn simulates_fleet(&self) -> bool {
        self.active.is_some()
    }
    pub fn assembly_effects(&mut self) -> Vec<crate::Value> {
        std::mem::take(&mut self.fleet.effects)
    }
    pub fn step(&mut self, host: &Host, w: &mut World, actor: &str, dt: f32) {
        if !self.initialized {
            self.initialized = true;
            self.room = room::Room::join();
            if self.room.is_some() {
                self.mode = true;
                self.draft = "Shared valley".into();
                if let Err(e) = self.open_shared(host, w, actor) {
                    self.bad_save = true;
                    blockloom_engine::say("Keeper", &format!("{e:?}"));
                    room::Room::checkpoint(json!({"error":true}));
                    return;
                }
            } else {
                match load(host, BOOK)
                    .and_then(|v| {
                        v.map(|j| serde_json_from::<Book>(j).map_err(Error::new))
                            .transpose()
                    })
                    .map(|b| b.map(|mut b| (b.upgrade(), b)))
                {
                    Ok(Some((true, b))) => {
                        self.book = b;
                        if self.book.distance == 10 {
                            self.book.distance = horizon::DEFAULT_RADIUS;
                        }
                        self.book.distance =
                            (self.book.distance.clamp(4, horizon::MAX_RADIUS) + 2) / 4 * 4;
                    }
                    Ok(None) => (),
                    _ => {
                        self.bad_save = true;
                        self.warn("Save index unreadable. Restore a backup.");
                    }
                }
                self.options(w, actor);
                self.enter(Title);
            }
        }
        if self.room.is_some() && self.bad_save {
            return;
        }
        sense::read(|s| {
            let mut keys = s.keys.clone();
            for b in &s.mouse_buttons {
                keys.insert(format!("mouse {b}"));
            }
            let (esc, enter) = SPECIAL.get();
            if esc {
                keys.insert("escape".into());
            }
            if enter {
                keys.insert("enter".into());
            }
            let (backspace, up, down) = EDIT_KEYS.get();
            if backspace {
                keys.insert("backspace".into());
            }
            if up {
                keys.insert("up arrow".into());
            }
            if down {
                keys.insert("down arrow".into());
            }
            if self.scale != SCALE.get() {
                self.scale = SCALE.get();
                self.redraw = true;
            }
            let scroll = WHEEL.replace(0);
            if scroll != 0 && self.screen == Screen::Game {
                self.slot.selected = (self.slot.selected as i32 - scroll).rem_euclid(9) as usize;
                self.redraw = true;
            }
            let pressed: HashSet<_> = keys.difference(&self.prev).cloned().collect();
            self.prev = keys;
            if pressed.contains("backspace")
                && !s.ui_focus.is_empty()
                && let Some(mut v) = text(s, &s.ui_focus)
            {
                v.pop();
                emit(Effect::SetUiProp {
                    id: s.ui_focus.clone(),
                    prop: blockloom_engine::blockloom_core::ui::UiProp::Value,
                    value: blockloom_engine::blockloom_core::value::Evaluated::Text(v),
                });
            }
            self.cooldown = (self.cooldown - dt).max(0.);
            self.block_delay -= dt;
            self.hud_clock -= dt;
            self.autosave -= dt;
            if self.timeout > 0. {
                self.timeout -= dt;
                if self.timeout <= 0. {
                    self.note.clear();
                    self.redraw = true;
                }
            }
            self.tick = dt;
            let action = self.click.take();
            let before = self.screen;
            self.exchange(w, actor, s, dt);
            if let Some(room) = &mut self.room
                && (std::mem::take(&mut room.save_now) || self.autosave <= 0.)
            {
                self.autosave = 10.;
                if self.save(host, w).is_err() {
                    self.warn("Save failed. Try /save again.");
                }
            }
            if self.active.is_some()
                && !self.guest()
                && (before == Screen::Game || self.room.is_some())
            {
                if self.spawn_delay == 0
                    && !pressed.contains("escape")
                    && ![7, 11, 12, 18]
                        .iter()
                        .any(|&k| pressed.contains(&self.book.binds[k]))
                {
                    self.fleet.advance(w, &mut self.slot, dt);
                    if before != Screen::Game && self.fleet.pilot.is_some() {
                        self.fleet.drive(w, &mut self.slot, dt, [0.; 3], false);
                        if let Some(pos) = self.fleet.pilot_position() {
                            self.slot.position = pos;
                        }
                    }
                }
                self.slot.hour = (self.slot.hour + f64::from(dt) / 50.).rem_euclid(24.);
            }
            let hour = if self.active.is_some() {
                self.slot.hour
            } else {
                daylight::MORNING
            };
            // Keep some air at eye level above the clouds. Longer views need thinner haze.
            let elevation = if self.active.is_some() {
                self.slot.position[1]
            } else {
                HOME[1]
            };
            let reach = (64. / self.book.distance.max(32) as f32).sqrt();
            let density = 0.00034 * reach * ((elevation - 50.).clamp(0., 2200.) * 0.0019).exp();
            emit(Effect::SetFogDensity { density });
            emit(Effect::SetTimeOfDay { time: hour as f32 });
            let ready = self.block_delay <= 0.;
            let result = if before == Screen::Game {
                self.play(s, &pressed, w, host, actor)
            } else {
                self.menu(s, &pressed, action, w, host, actor)
            };
            let shift = if self.active.is_some() {
                self.slot.shift
            } else {
                [0; 3]
            };
            if shift != w.shift {
                w.shift = shift;
                self.fleet.reset_poses(w, &self.slot);
            }
            self.update_view(s, w);
            #[cfg(target_arch = "wasm32")]
            rays::update(
                w,
                self.slot.position,
                s.atmosphere.ray_tracing && self.active.is_some(),
            );
            let playing = self.screen == Screen::Game;
            let broken = std::mem::take(&mut self.fleet.broken);
            if playing && broken > 0 {
                let unit = if broken == 1 { "block" } else { "blocks" };
                self.note = format!("Impact broke {broken} {unit}");
                self.timeout = 1.8;
                self.redraw = true;
                self.sound(actor, "tap", 0.7);
            }
            if !playing {
                controls::show_ghost(None);
            }
            let held = (playing && self.display.hand()).then(|| {
                let stack = self.slot.stack(self.slot.selected);
                if self.slot.creative || stack.count > 0 {
                    stack.item
                } else {
                    0
                }
            });
            let [vx, _, vz] = self.motion.velocity();
            hand::update(
                w,
                held,
                vx * vx + vz * vz > 0.04,
                playing && ready && self.block_delay > 0.,
            );
            if let Err(e) = result {
                blockloom_engine::say("Keeper", &format!("{e:?}"));
                self.warn("Save unavailable. Check the run log.");
            }
            if self.spawn_delay > 0 && self.screen == Screen::Game {
                self.spawn_delay -= 1;
            }
            if self.redraw || playing && self.display.hud() && self.hud_clock <= 0. {
                self.draw(s, w);
                self.redraw = false;
                self.hud_clock = 0.14;
            }
        });
    }
}
