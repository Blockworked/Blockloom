//! A trip in a running game: what blocks ask of it, what hats hear, which
//! actors it moves and the picture it asks the GPU for.
//!
//! The trip itself is [`Voyage`]. What is here besides, such as who is looked
//! from, which way the ship faces and a replay, never reaches it.

use super::setup::{Moves, SHIP, Setup, Who};
use super::vector::{V3, v3};
use super::view::{Answer, Eye, GROUP, KERNEL, ROWS, pack};
use super::voyage::{Act, Drive, Event, MOST_ACTS, Replay, Save, State, Voyage, explain};
use crate::{event, text, trouble};
use blockloom_plugin_sdk::{Host, Value, gpu, json};

/// Seconds between two saves while it goes on.
const SAVE_EVERY: f64 = 5.0;

pub struct Play {
    pub setup: Setup,
    pub voyage: Voyage,
    replay: Option<Replay>,
    /// Who the picture is seen from.
    from: Who,
    yaw: f64,
    pitch: f64,
    message: String,
    unsaved: bool,
    since_save: f64,
    /// What each actor was last told, to say only what changes.
    placed: Vec<(String, Option<V3>, Option<bool>)>,
    /// The size the picture's buffer has.
    size: (u32, u32),
}

/// The statement blocks.
pub const ACTIONS: &[&str] = &[
    "ship_fly",
    "ship_point",
    "ship_turn",
    "ship_coast",
    "ship_hold",
    "take_from",
    "send_signal",
    "trip_pace",
    "trip_restart",
    "trip_save",
    "trip_load",
    "trip_erase",
    "trip_replay",
    "trip_end_replay",
    "view_from",
];

/// What the reporters answer where there is no trip to ask.
pub fn nothing(op: &str) -> Option<Value> {
    Some(match op {
        "own_clock" | "clock_rate" | "clock_in_light" | "light_age" | "light_shift"
        | "ship_depth" | "ship_speed" | "ship_weight" | "ship_yaw" | "ship_pitch"
        | "distance_to" | "amount_in" | "part_of" | "taken_from" | "clock_gap" | "map_time" => {
            json!(0)
        }
        "can_see" | "is_with" | "trip_replaying" => json!(false),
        "ship_doing" | "light_state" | "stage_of" | "stage_seen" | "last_signal" | "why_clocks"
        | "trip_ended" | "trip_message" | "trip_mark" | "body_sample" | "viewed_from" => json!(""),
        _ => return None,
    })
}

fn key(slot: &str) -> String {
    format!("trips/{slot}.json")
}

fn round(n: f64) -> Value {
    json!((n * 1e6).round() / 1e6)
}

fn rounded(v: V3) -> Value {
    json!(v.0.map(|n| (n * 1e6).round() / 1e6))
}

impl Play {
    pub fn new(setup: Setup) -> Play {
        let (yaw, pitch) = setup.ship.as_ref().map_or((0.0, 0.0), |s| (s.yaw, s.pitch));
        Play {
            voyage: Voyage::new(&setup),
            replay: None,
            from: if setup.ship.is_some() { SHIP } else { 1 },
            yaw,
            pitch,
            message: String::new(),
            unsaved: false,
            since_save: 0.0,
            placed: vec![],
            size: (0, 0),
            setup,
        }
    }

    /// The trip on show: a replay's while one plays.
    fn state(&self) -> &State {
        self.replay
            .as_ref()
            .map_or(&self.voyage.state, |r| &r.state)
    }

    pub fn begin(&mut self, host: &Host, out: &mut Vec<Value>) {
        if self.setup.autosave {
            let slot = self.setup.slot.clone();
            match self.load(host, &slot) {
                Ok(true) => out.push(event("trip_opened", vec![json!(slot)])),
                Ok(false) => {}
                Err(err) => out.push(trouble(err)),
            }
        }
        self.first(out);
    }

    /// Tells what is so at the start, or after a save was opened.
    fn first(&mut self, out: &mut Vec<Value>) {
        let mut events = Vec::new();
        self.voyage.state.tell_stages(&self.setup, &mut events);
        self.tell(events, out);
        self.placed.clear();
        self.place(out);
    }

    /// One step of the game.
    pub fn step(&mut self, host: &Host, dt: f64, out: &mut Vec<Value>) {
        if let Some(replay) = &mut self.replay {
            replay.advance(&self.setup, &self.voyage);
            if replay.is_over() {
                self.replay = None;
                self.message = "That was the replay".into();
                out.push(event("trip_replayed", vec![]));
            }
        } else {
            let mut events = Vec::new();
            self.voyage.advance(&self.setup, dt, &mut events);
            self.unsaved |= self.voyage.state.over.is_none() || !events.is_empty();
            self.tell(events, out);
        }
        self.place(out);
        self.since_save += dt;
        if self.setup.autosave && self.unsaved && self.since_save >= SAVE_EVERY {
            let slot = self.setup.slot.clone();
            if let Err(err) = self.save(host, &slot) {
                out.push(trouble(err));
            }
        }
    }

    /// The hats for what just happened.
    fn tell(&mut self, events: Vec<Event>, out: &mut Vec<Value>) {
        let who = |who: Who| json!(self.setup.who(who));
        for happened in events {
            match happened {
                Event::Left(p) => out.push(event("ship_left", vec![who(p + 1)])),
                Event::Met(p) => {
                    let met = self.voyage.state.meetings.last();
                    if let Some(met) = met.filter(|m| m.place == p) {
                        self.message = explain(&self.setup, met);
                    }
                    out.push(event("ship_met", vec![who(p + 1)]));
                }
                Event::Stage(p, stage) => {
                    let process = &self.setup.processes[p];
                    let name = process.stage_name(stage);
                    out.push(event("stage", vec![json!(process.name), json!(name)]));
                }
                Event::Took(p, much) => {
                    let name = &self.setup.processes[p].name;
                    out.push(event("taken", vec![json!(name), round(much)]));
                }
                Event::Came(letter) => out.push(event(
                    "signal",
                    vec![who(letter.to), who(letter.from), json!(letter.text)],
                )),
                Event::Pulse(p) => out.push(event("pulse", vec![who(p + 1)])),
                Event::Ended(over) => {
                    self.message = match over {
                        super::voyage::Over::Horizon => {
                            "The ship is at the horizon, and what this space covers ends there. Its own clock never stopped. Open a save or start again.".into()
                        }
                        super::voyage::Over::Edge => {
                            "The ship is past the edge of this space. Open a save or start again.".into()
                        }
                    };
                    out.push(event("trip_ended", vec![json!(over.word())]));
                }
                Event::Refused(why) => {
                    self.message = why;
                    out.push(event("trip_refused", vec![]));
                }
            }
        }
    }

    fn is_near(&self, place: usize) -> bool {
        self.state().with[place] || self.from == place + 1
    }

    /// Keeps the actors where their trip has them, and shows things near by
    /// while the picture shows the rest.
    fn place(&mut self, out: &mut Vec<Value>) {
        let setup = &self.setup;
        let state = self.state();
        let mut now: Vec<(String, Option<V3>, Option<bool>)> = Vec::new();
        if let (Some(ship), Some(body)) = (&setup.ship, state.ship) {
            now.push((ship.actor.clone(), Some(body.x), None));
        }
        for (i, place) in setup.places.iter().enumerate() {
            let moves = !matches!(place.moves, Moves::Set(c) if c.way == super::course::Way::Still);
            let Some(spot) = state.spot(setup, i + 1) else {
                continue;
            };
            if moves {
                now.push((place.actor.clone(), Some(spot.x), None));
            }
            for sight in setup.sights.iter().filter(|s| s.on == i) {
                let found = sight.follows.and_then(|p| state.found(setup, p));
                let walked = found.filter(|_| !sight.spots.is_empty()).map(|found| {
                    let count = setup.processes[sight.follows.unwrap_or(0)].stage_count();
                    let at = |stage: usize| sight.spots.get(stage).copied();
                    let here = at(found.stage).unwrap_or(V3::ZERO);
                    let last = at((found.stage + count - 1) % count).unwrap_or(here);
                    let s = (found.part / 0.2).clamp(0.0, 1.0);
                    let s = s * s * (3.0 - 2.0 * s);
                    last * (1.0 - s) + here * s
                });
                let goes = (moves && sight.actor != place.actor) || walked.is_some();
                let at = goes.then(|| spot.x + sight.offset + walked.unwrap_or(V3::ZERO));
                now.push((
                    sight.actor.clone(),
                    at,
                    (sight.swaps && setup.look.shown).then(|| self.is_near(i)),
                ));
            }
        }
        for (i, (actor, at, seen)) in now.iter().enumerate() {
            let before = self.placed.get(i);
            let at = at.filter(|_| before.is_none_or(|b| b.1 != *at));
            let seen = seen.filter(|_| before.is_none_or(|b| b.2 != *seen));
            if at.is_none() && seen.is_none() {
                continue;
            }
            let mut change = json!({"effect": "actor", "actor": actor});
            if let Some(at) = at {
                change["position"] = json!(at.0.map(|n| n as f32));
            }
            if let Some(seen) = seen {
                change["visible"] = json!(seen);
            }
            out.push(change);
        }
        self.placed = now;
    }

    /// Asks for this frame's picture, from where the camera is.
    pub fn draw(&mut self, view: &Value, out: &mut Vec<Value>) {
        if !self.setup.look.shown {
            return;
        }
        let Some(eye) = self.eye(view) else { return };
        let near: Vec<bool> = (0..self.setup.places.len())
            .map(|p| self.is_near(p))
            .collect();
        let scene = pack(&self.setup, self.state(), &eye, &near, Answer::Picture);
        if self.size == (0, 0) {
            out.push(gpu::buffer("scene", (ROWS * 4) as u32));
        }
        if self.size != (eye.width, eye.height) {
            self.size = (eye.width, eye.height);
            out.push(gpu::buffer("pixels", eye.width * eye.height));
        }
        out.push(gpu::write_f32("scene", 0, &scene));
        out.push(gpu::dispatch(
            KERNEL,
            &[("scene", "scene"), ("pixels", "pixels")],
            [eye.width.div_ceil(GROUP), eye.height.div_ceil(GROUP), 1],
        ));
        out.push(json!({
            "effect": "backdrop", "buffer": "pixels",
            "width": eye.width, "height": eye.height,
            "forward": eye.forward.0, "up": eye.up.0, "fov_y": eye.fov,
            "intensity": self.setup.look.bright,
        }));
    }

    fn eye(&self, view: &Value) -> Option<Eye> {
        let three = |name: &str| -> Option<V3> {
            let list = view[name].as_array()?;
            let at = |i: usize| list.get(i).and_then(Value::as_f64);
            Some(V3([at(0)?, at(1)?, at(2)?]))
        };
        let state = self.state();
        let spot = state.spot(&self.setup, self.from)?;
        let space = &self.setup.space;
        let camera = three("position")?;
        let clear = space
            .hole
            .is_none_or(|h| space.radius(camera) > 1.02 * h.size);
        let x = if clear { camera } else { spot.x };
        // At the horizon itself no path can be followed back: look from a
        // thousandth above it.
        let x = match space.hole {
            Some(h) if space.radius(x) < 1.001 * h.size => {
                let out = (x - h.at).unit().unwrap_or(v3(0.0, 1.0, 0.0));
                h.at + out * (1.001 * h.size)
            }
            _ => x,
        };
        // The camera goes along with whoever it looks for.
        let p = space
            .momentum(x, spot.v)
            .or_else(|| space.momentum(spot.x, spot.v))?;
        let (wide, high) = (
            view["viewport_width"].as_f64()?,
            view["viewport_height"].as_f64()?,
        );
        let rows = self.setup.look.rows;
        let columns = (f64::from(rows) * (wide / high).clamp(0.1, 6.0)).round() as u32;
        Some(Eye {
            x,
            p,
            forward: three("forward")?,
            up: three("up")?,
            fov: view["fov_y"].as_f64()?.clamp(1.0, 170.0),
            width: columns.clamp(8, 4096),
            height: rows,
        })
    }

    fn who(&self, args: &Value, slot: &str) -> Result<Who, String> {
        let name = text(args, slot);
        self.setup.named(name).ok_or_else(|| {
            let names: Vec<&str> = self.setup.names().collect();
            format!(
                "There's nobody called {name:?} here: use {}",
                names.join(", ")
            )
        })
    }

    fn a_place(&self, args: &Value, slot: &str) -> Result<usize, String> {
        match self.who(args, slot)? {
            SHIP => Err("Pick a place and not the ship".into()),
            place => Ok(place - 1),
        }
    }

    fn process(&self, args: &Value) -> Result<usize, String> {
        let name = text(args, "process");
        self.setup.process_named(name).ok_or_else(|| {
            let names: Vec<&str> = (self.setup.processes.iter())
                .map(|p| p.name.as_str())
                .collect();
            format!(
                "There's no local process {name:?} here: use {}",
                names.join(", ")
            )
        })
    }

    pub fn save(&mut self, host: &Host, slot: &str) -> Result<(), String> {
        let save = self.voyage.save(&self.setup);
        let words = serde_json::to_string(&save).map_err(|e| e.to_string())?;
        host.call_json("save.write", &json!({"key": key(slot), "text": words}))
            .map_err(|_| {
                "This couldn't be saved: check there's room and that the plugin may save"
                    .to_string()
            })?;
        (self.unsaved, self.since_save) = (false, 0.0);
        Ok(())
    }

    pub fn save_left(&mut self, host: &Host) -> Result<(), String> {
        if !self.setup.autosave || !self.unsaved {
            return Ok(());
        }
        let slot = self.setup.slot.clone();
        self.save(host, &slot)
    }

    fn load(&mut self, host: &Host, slot: &str) -> Result<bool, String> {
        let found = host
            .call_json("save.read", &json!({"key": key(slot), "as": "text"}))
            .map_err(|_| "Saves can't be read here".to_string())?;
        if found["found"] != true {
            return Ok(false);
        }
        let save: Save = serde_json::from_str(found["text"].as_str().unwrap_or_default())
            .map_err(|_| "This save is damaged: start again".to_string())?;
        self.voyage = Voyage::open(&self.setup, save)?;
        (self.replay, self.unsaved) = (None, false);
        Ok(true)
    }

    fn slot(&self, args: &Value) -> Result<String, String> {
        let slot = match text(args, "slot") {
            "" => self.setup.slot.clone(),
            given => given.to_string(),
        };
        if crate::model::slot_is_plain(&slot) {
            return Ok(slot);
        }
        Err(format!(
            "Save slot {slot:?} won't do: use 1 to 40 letters, numbers, dashes or underscores"
        ))
    }

    fn fly(&mut self, act: Act, out: &mut Vec<Value>) {
        if self.replay.is_some() {
            self.message = "This is a replay: go back to now to do anything".into();
            out.push(event("trip_refused", vec![]));
            return;
        }
        let mut events = Vec::new();
        self.voyage.act(&self.setup, act, &mut events);
        self.unsaved = true;
        self.tell(events, out);
    }

    /// The statement blocks. An `Err` is a mistake in the script.
    pub fn act(
        &mut self,
        host: &Host,
        op: &str,
        args: &Value,
        out: &mut Vec<Value>,
    ) -> Result<(), String> {
        let number = |slot: &str| {
            args[slot]
                .as_f64()
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("{slot} needs a number, and {} isn't one", args[slot]))
        };
        if op.starts_with("ship_") && self.setup.ship.is_none() {
            return Err("There's no ship here: add a Flown ship to an actor".into());
        }
        match op {
            "ship_point" => {
                self.yaw = number("yaw")?.rem_euclid(360.0);
                self.pitch = number("pitch")?.clamp(-89.0, 89.0);
            }
            "ship_turn" => {
                self.yaw = (self.yaw + number("yaw")?).rem_euclid(360.0);
                self.pitch = (self.pitch + number("pitch")?).clamp(-89.0, 89.0);
            }
            "ship_fly" => {
                let push =
                    [number("ahead")?, number("right")?, number("up")?].map(|n| n.clamp(-1.0, 1.0));
                // To a hundredth of a degree, so a hand that shakes isn't
                // many acts.
                let plain = |n: f64| (n * 100.0).round() / 100.0;
                let (yaw, pitch) = (plain(self.yaw), plain(self.pitch));
                self.fly(Act::Burn { push, yaw, pitch }, out);
            }
            "ship_coast" => self.fly(Act::Coast, out),
            "ship_hold" => self.fly(Act::Hold, out),
            "take_from" => {
                let process = self.process(args)?;
                self.fly(Act::Take(process), out);
            }
            "send_signal" => {
                let (from, to) = (self.who(args, "from")?, self.who(args, "to")?);
                if from == to {
                    return Err("A signal needs someone else to go to".into());
                }
                let text = match &args["text"] {
                    Value::String(text) => text.clone(),
                    other => other.to_string(),
                };
                self.fly(Act::Send { from, to, text }, out);
            }
            "trip_pace" => {
                let pace = number("pace")?;
                if !(0.0..=100.0).contains(&pace) {
                    return Err(format!("The trip's pace can't be {pace}: use 0 to 100"));
                }
                self.fly(Act::Pace(pace), out);
            }
            "trip_restart" => {
                self.voyage = Voyage::new(&self.setup);
                (self.replay, self.unsaved) = (None, true);
                self.message.clear();
                if let Some(ship) = &self.setup.ship {
                    (self.yaw, self.pitch) = (ship.yaw, ship.pitch);
                }
                self.first(out);
            }
            "trip_save" => {
                let slot = self.slot(args)?;
                self.save(host, &slot)?;
                self.message = "Saved".into();
                out.push(event("trip_saved", vec![json!(slot)]));
            }
            "trip_load" => {
                let slot = self.slot(args)?;
                if self.load(host, &slot)? {
                    self.message = "Opened".into();
                    out.push(event("trip_opened", vec![json!(slot)]));
                    self.first(out);
                } else {
                    self.message = "Nothing is saved there".into();
                }
            }
            "trip_erase" => {
                let slot = self.slot(args)?;
                host.call_json("save.delete", &json!({"key": key(&slot)}))
                    .map_err(|e| e.message)?;
                self.message = "Erased".into();
            }
            "trip_replay" => match Replay::new(&self.setup, &self.voyage) {
                Some(replay) => self.replay = Some(replay),
                None => {
                    self.message = format!(
                        "This trip can't be replayed: more than {MOST_ACTS} things were done on it"
                    );
                    out.push(event("trip_refused", vec![]));
                }
            },
            "trip_end_replay" => self.replay = None,
            "view_from" => self.from = self.who(args, "who")?,
            _ => return Err(format!("{op} isn't something a trip does")),
        }
        Ok(())
    }

    /// The reporters. None of them changes anything.
    pub fn read(&self, op: &str, args: &Value) -> Option<Result<Value, String>> {
        let (setup, state) = (&self.setup, self.state());
        let space = &setup.space;
        let seen = |slot: &str| self.a_place(args, slot).map(|p| state.seen[p]);
        let ship = state.ship;
        let known = |n: Option<f64>| round(n.unwrap_or(0.0));
        let ready = |v: Value| Some(Ok(v));
        match op {
            "own_clock" => Some(self.who(args, "who").map(|w| known(state.own(setup, w)))),
            "clock_rate" => Some(self.who(args, "who").map(|w| {
                let spot = state.spot(setup, w);
                known(spot.and_then(|s| {
                    // Next to a still clock far away.
                    let rate = space.rate(s.x, s.v)?;
                    let p = space.momentum(s.x, s.v)?;
                    let still = space.still_rate(space.radius(s.x));
                    let energy = space.energy(s.x, p);
                    debug_assert!(rate > 0.0);
                    Some(still * still / energy)
                }))
            })),
            "clock_in_light" => Some(seen("place").map(|s| known(s.map(|s| s.own)))),
            "light_age" => Some(seen("place").map(|s| known(s.map(|s| state.t - s.left)))),
            "light_shift" => Some(seen("place").map(|s| known(s.map(|s| s.shift)))),
            "can_see" => Some(
                self.a_place(args, "place")
                    .map(|p| json!(self.sight_line(p) == "clear")),
            ),
            "light_state" => Some(
                self.a_place(args, "place")
                    .map(|p| json!(self.sight_line(p))),
            ),
            "map_time" => ready(round(state.t)),
            "ship_depth" => ready(known(
                ship.and_then(|b| space.hole.map(|h| space.radius(b.x) / h.size)),
            )),
            "ship_speed" => ready(known(ship.map(|b| b.speed(space) / space.c))),
            "ship_weight" => ready(round(state.felt)),
            "ship_yaw" => ready(round(self.yaw)),
            "ship_pitch" => ready(round(self.pitch)),
            "ship_doing" => ready(json!(match (state.over, state.drive) {
                _ if ship.is_none() => "",
                (Some(over), _) => over.word(),
                (_, Drive::Coast) => "falling free",
                (_, Drive::Burn(_)) => "burning",
                (_, Drive::Hold) if state.weak => "too weak to hold",
                (_, Drive::Hold) => "holding",
            })),
            "distance_to" => Some(self.a_place(args, "place").map(|p| {
                let spot = state.spot(setup, p + 1);
                known(ship.zip(spot).map(|(b, s)| (b.x - s.x).length()))
            })),
            "is_with" => Some(self.a_place(args, "place").map(|p| json!(state.with[p]))),
            "stage_of" | "stage_seen" | "amount_in" | "part_of" => {
                Some(self.process(args).map(|i| {
                    let process = &setup.processes[i];
                    let found = if op == "stage_seen" {
                        state.found_seen(setup, i)
                    } else {
                        state.found(setup, i)
                    };
                    match op {
                        "amount_in" => known(found.map(|f| f.holds)),
                        "part_of" => known(found.map(|f| f.part)),
                        _ => json!(found.map_or("no record", |f| process.stage_name(f.stage))),
                    }
                }))
            }
            "taken_from" => Some(self.process(args).map(|i| round(state.taken[i]))),
            "last_signal" => Some(self.who(args, "who").map(|w| {
                let letter = state.letters.iter().rev().find(|l| l.to == w);
                json!(letter.map_or("", |l| l.text.as_str()))
            })),
            "clock_gap" | "why_clocks" => Some(self.a_place(args, "place").map(|p| {
                let met = state.meetings.iter().rev().find(|m| m.place == p);
                if op == "clock_gap" {
                    known(met.map(|m| m.gap()))
                } else {
                    json!(met.map_or_else(
                        || "The ship hasn't come back there yet.".to_string(),
                        |m| explain(setup, m)
                    ))
                }
            })),
            "trip_ended" => ready(json!(state.over.map_or("", |o| o.word()))),
            "trip_message" => ready(json!(self.message)),
            "trip_mark" => ready(json!(self.voyage.state.mark())),
            "trip_replaying" => ready(json!(self.replay.is_some())),
            "viewed_from" => ready(json!(setup.who(self.from))),
            "body_sample" => Some(
                self.who(args, "who")
                    .map(|w| json!(self.sample(w).to_string())),
            ),
            _ => None,
        }
    }

    /// Where a body is in the shared terms other systems can take: whose it
    /// is, when, in which frame, and who already pulls on it.
    fn sample(&self, who: Who) -> Value {
        let (setup, state) = (&self.setup, self.state());
        let Some(spot) = state.spot(setup, who) else {
            return Value::Null;
        };
        let id = match who {
            SHIP => setup.ship.as_ref().map_or("", |s| s.actor.as_str()),
            place => setup.places[place - 1].actor.as_str(),
        };
        let own = setup.space.hole.is_some();
        json!({
            "body": id,
            "frame": {
                "id": "com.blockworked.relativity/map",
                "origin": rounded(setup.middle),
                "axes": "scene",
                "length": "scene units",
                "time": "seconds",
                "slices": if own { "rain time round a still hole" } else { "inertial" },
            },
            "epoch": state.t,
            "position": rounded(spot.x - setup.middle),
            "velocity": rounded(spot.v),
            "own_time": spot.own,
            "gravity": if own { "com.blockworked.relativity" } else { "none" },
            "fresh": state.over.is_none(),
        })
    }

    /// What is between the ship and the light it sees a place by.
    fn sight_line(&self, place: usize) -> &'static str {
        let (setup, state) = (&self.setup, self.state());
        let Some(ship) = state.ship else {
            return "no ship";
        };
        if state.seen[place].is_none() {
            return "no record";
        }
        let guess = state.seen[place].map(|s| s.left);
        let Some((left, _, way)) = state.light_at(setup, place, ship.x, state.t, guess) else {
            return "no record";
        };
        if state.is_hidden(setup, place, ship.x, &way, state.t - left) {
            "behind something"
        } else {
            "clear"
        }
    }
}
