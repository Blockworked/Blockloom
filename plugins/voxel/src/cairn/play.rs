use super::*;

impl Slot {
    pub(super) fn absolute(&self) -> [f64; 3] {
        [0, 1, 2].map(|k| self.position[k] as f64 + self.shift[k] as f64)
    }
    fn relocate(&mut self, pos: [f64; 3]) {
        for k in 0..3 {
            self.shift[k] = if k == 1 {
                0
            } else {
                (pos[k] / 4096.).round() as i32 * 4096
            };
            self.position[k] = (pos[k] - self.shift[k] as f64) as f32;
        }
    }
    pub(super) fn rebase(&mut self) {
        if self.position[0].abs() > 3072. || self.position[2].abs() > 3072. {
            self.relocate(self.absolute());
        }
    }

    pub(super) fn stack(&self, i: usize) -> Stack {
        if self.creative {
            Stack {
                item: self.bar[i],
                count: 0,
            }
        } else {
            self.bag[i]
        }
    }
    fn give(&mut self, item: u16, count: u16) -> bool {
        let space: u32 = self
            .bag
            .iter()
            .filter(|s| s.item == 0 || s.item == item)
            .map(|s| u32::from(64 - s.count))
            .sum();
        if item == 0 || item >= ITEMS.len() as u16 || count == 0 || space < count as u32 {
            return false;
        }
        let mut left = count;
        for target in [item, 0] {
            for s in &mut self.bag {
                if s.item != target {
                    continue;
                }
                let n = left.min(64 - s.count);
                s.item = item;
                s.count += n;
                left -= n;
                if left == 0 {
                    return true;
                }
            }
        }
        false
    }
    fn craft(&mut self, recipe: usize) -> bool {
        let (material, mut needed, product, count) =
            [(5, 1, 9, 4), (1, 2, 8, 2), (4, 3, 10, 2)][recipe];
        let mut next = self.clone();
        for s in &mut next.bag {
            if s.item != material {
                continue;
            }
            let used = s.count.min(needed);
            s.count -= used;
            needed -= used;
            if s.count == 0 {
                *s = Stack::default();
            }
            if needed == 0 {
                break;
            }
        }
        if needed != 0 || !next.give(product, count) {
            return false;
        }
        self.bag = next.bag;
        true
    }
    fn combine(&mut self, a: usize, b: usize) {
        let (x, y) = (self.bag[a], self.bag[b]);
        if a == b {
            return;
        }
        if x.item == y.item && y.count < 64 {
            let n = x.count.min(64 - y.count);
            self.bag[b].count += n;
            self.bag[a].count -= n;
            if self.bag[a].count == 0 {
                self.bag[a] = Stack::default();
            }
        } else {
            self.bag.swap(a, b);
        }
    }
}
fn cell(x: i32, y: i32, z: i32) -> [i32; 3] {
    [x + 8208, y, z + 8208]
}
impl Game {
    pub(super) fn tell(&mut self, msg: impl Into<String>) {
        let line = msg.into();
        self.chat.push(line.clone());
        if self.chat.len() > 60 {
            self.chat.remove(0);
        }
        self.warn(&line);
    }
    fn command(
        &mut self,
        host: &Host,
        w: &mut World,
        actor: &str,
        line: &str,
    ) -> Result<(), Error> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(());
        }
        self.log.push(line.to_owned());
        if self.log.len() > 40 {
            self.log.remove(0);
        }
        if !line.starts_with('/') {
            if let Some(room) = &mut self.room {
                room.speak(line);
            } else {
                self.tell(format!("Keeper  {line}"));
            }
            return Ok(());
        }
        let words = line.to_ascii_lowercase();
        let args = words.split_whitespace().collect::<Vec<_>>();
        match args.as_slice() {
            ["/orbit"] | ["/time", _, ..] if self.guest() => {
                self.tell("Only the host can change this.")
            }
            ["/give", ..] if self.waiting() => {
                self.tell("Waiting for the host to confirm your edit.")
            }
            ["/help"] => {
                self.tell("/gamemode survival|creative    /give block [count]");
                self.tell("/time [sunrise|day|noon|sunset|night|hour]");
                self.tell("/tp x y z    /home    /where    /seed    /save    /clear");
                self.tell("/sky    /board [1-3]    /pilot    /orbit");
            }
            ["/gamemode" | "/mode" | "/gm", m]
                if matches!(*m, "creative" | "survival" | "0" | "1" | "s" | "c") =>
            {
                self.set_mode(actor, matches!(*m, "creative" | "1" | "c"));
            }
            ["/give", item, ..] if args.len() <= 3 => {
                let count = args
                    .get(2)
                    .copied()
                    .unwrap_or("1")
                    .parse::<u16>()
                    .unwrap_or(0);
                if let Some(n) = ITEMS.iter().position(|i| i == item)
                    && (1..=64).contains(&count)
                {
                    if self.slot.creative {
                        self.slot.bar[self.slot.selected] = n as u16;
                        self.tell(format!("Selected {item}"))
                    } else if self.slot.give(n as u16, count) {
                        self.tell(format!("Collected {count} {item}"))
                    } else {
                        self.tell("Pack full. Free a slot first.")
                    }
                } else {
                    self.tell("Use /give with a block name and a count from 1 to 64.")
                }
            }
            ["/tp", x, y, z] => {
                let pos = [x, y, z].map(|v| v.parse::<f64>().unwrap_or(f64::NAN));
                if pos[0].abs() <= 1e9 && pos[2].abs() <= 1e9 && (1.0..=3000.).contains(&pos[1]) {
                    self.teleport(actor, pos);
                    self.tell("Travelled to the new position")
                } else {
                    self.tell("Use /tp x y z with height 1 to 3000 and X/Z within one billion.")
                }
            }
            ["/sky"] => {
                let [x, y, z] = crate::worldgen::sky::hub(crate::worldgen::seed32(w.seed));
                self.teleport(actor, [x as f64 + 0.5, y as f64 + 2., z as f64 + 44.5]);
                self.tell("The Orrery. Use /board to ride an airship.")
            }
            ["/board"] | ["/board", _] => {
                let n = args.get(1).map_or(1, |s| s.parse::<usize>().unwrap_or(0));
                if let Some(pos) = n
                    .checked_sub(1)
                    .and_then(|i| self.fleet.boarding(&self.slot, i))
                {
                    self.slot.flying = false;
                    self.teleport(actor, pos);
                    self.tell("Aboard. Use /pilot to take the helm or /sky to return.")
                } else {
                    self.tell("Choose an airship with /board 1, 2 or 3.")
                }
            }
            ["/pilot"] => {
                if !self.helm(actor) {
                    self.tell("Board an airship first with /board 1, 2 or 3.")
                }
            }
            ["/orbit"] => {
                if let Some(i) = self.fleet.aboard(self.slot.position) {
                    if !self.fleet.resume(w, &mut self.slot, i) {
                        self.tell("Orbit or boarding space blocked. Clear the path first.");
                        return Ok(());
                    }
                    let pos = self.fleet.boarding(&self.slot, i).unwrap();
                    self.teleport(actor, pos);
                    self.tell("Back in orbit.")
                } else {
                    self.tell("Board the ship you want to return to orbit.")
                }
            }
            ["/home"] => self.teleport(actor, HOME.map(f64::from)),
            ["/time"] => {
                let minutes = (self.slot.hour * 60.) as u32;
                self.tell(format!("Time  {:02}:{:02}", minutes / 60, minutes % 60));
            }
            ["/time", arg] | ["/time", "set", arg] => {
                if let Some(t) = super::daylight::parse(arg) {
                    self.slot.hour = t;
                } else {
                    self.tell("Unknown time: use sunrise, day, noon, sunset, night or an hour from 0 to 23.");
                }
            }
            ["/seed"] => self.tell(format!("World seed  {}", self.slot.seed)),
            ["/where"] => {
                let [x, y, z] = self.slot.absolute();
                self.tell(format!("Position  {x:.1}  {y:.1}  {z:.1}"))
            }
            ["/clear"] => {
                self.chat.clear();
                self.note.clear();
            }
            ["/save"] => {
                self.save(host, w)?;
                self.tell(if self.room.is_some() {
                    "Saving to this browser…"
                } else {
                    "World saved"
                });
            }
            _ => self.tell("Unknown command. Type /help for the list."),
        }
        Ok(())
    }
    pub(super) fn set_mode(&mut self, _actor: &str, creative: bool) {
        self.slot.creative = creative;
        self.slot.flying = false;
        self.motion.stop();
        self.redraw = true;
        self.tell(if creative {
            "Creative mode"
        } else {
            "Survival mode"
        });
    }
    pub(super) fn aim(&self, s: &Sensors, w: &World) -> Option<fleet::Target> {
        self.cast(
            s,
            w,
            matches!(self.slot.stack(self.slot.selected).item, 0 | 28),
        )
    }
    fn cast(&self, s: &Sensors, w: &World, water: bool) -> Option<fleet::Target> {
        // Use a matching fixed-step eye and hull, even after a frame with several ticks.
        let mut eye = self.motion.camera_anchor(self.slot.position);
        eye[1] += 0.68;
        if self.views.piloting && self.fleet.pilot.is_some() {
            return None;
        }
        let shoulder = if self.views.walking && self.fleet.pilot.is_none() {
            view::shoulder(s.camera.forward)
        } else {
            [0.; 3]
        };
        let start = eye;
        eye = [0, 1, 2].map(|k| eye[k] + shoulder[k]);
        let origin = [0, 1, 2].map(|i| eye[i] - w.origin[i]);
        let reach = if self.slot.creative { 10. } else { 6. };
        let liquid = water
            .then(|| {
                crate::ray::water_shifted(
                    self.slot.shift,
                    &w.grid,
                    &self.levels,
                    origin,
                    s.camera.forward,
                    reach,
                )
            })
            .flatten();
        let ground = liquid
            .or_else(|| {
                crate::ray::cast_shifted(self.slot.shift, &w.grid, origin, s.camera.forward, reach)
            })
            .map(|hit| fleet::Target {
                ship: None,
                block: w.grid.get(hit.cell),
                hit,
            });
        let target = self
            .fleet
            .pick(eye, s.camera.forward, reach, ground)
            .filter(|t| t.ship.is_some() || t.block <= 28)?;
        if shoulder != [0.; 3] {
            // The camera can see round corners. The player's hands cannot.
            use blockloom_engine::bevy::prelude::Vec3;
            let path = Vec3::from(shoulder) + Vec3::from(s.camera.forward) * target.hit.distance;
            let distance = path.length();
            if distance > reach {
                return None;
            }
            let dir = path.normalize_or_zero().to_array();
            let origin = [0, 1, 2].map(|k| start[k] - w.origin[k]);
            let end = (distance - 0.01).max(0.);
            if crate::ray::cast_shifted(self.slot.shift, &w.grid, origin, dir, end).is_some()
                || self.fleet.pick(start, dir, end, None).is_some()
            {
                return None;
            }
        }
        Some(target)
    }
    fn placement(&self, w: &World, target: fleet::Target) -> Option<controls::Ghost> {
        let pos = target.hit.before();
        let p = self.slot.position;
        if let Some(i) = target.ship {
            if self.slot.stack(self.slot.selected).item == 28 || target.is_helm() {
                return None;
            }
            return self.fleet.fit(w, i, pos, p, self.motion.height());
        }
        let center = [0, 1, 2].map(|k| (pos[k] - self.slot.shift[k]) as f32 + w.origin[k] + 0.5);
        (w.grid.contains(pos)
            && matches!(w.grid.get(pos), 0 | 28..=32)
            && !(0..3).all(|k| {
                (center[k] - p[k]).abs() < [0.86, 0.50 + self.motion.height() * 0.5, 0.86][k]
            })
            && self.room.as_ref().is_none_or(|room| {
                room.clear_of_players([0, 1, 2].map(|k| pos[k] as f64 + w.origin[k] as f64 + 0.5))
            })
            && self.fleet.clear_of_ships(center))
        .then_some(controls::Ghost::fixed(center))
    }
    fn set_view_pitch(&self, actor: &str) {
        emit(Effect::SetCameraPitch {
            actor: actor.into(),
            degrees: if self.views.piloting { -18. } else { -5. },
        });
    }
    fn helm(&mut self, actor: &str) -> bool {
        let Some(msg) = self.fleet.helm(&mut self.slot) else {
            return false;
        };
        self.clipped = false;
        self.motion = Default::default();
        move_to(actor, self.slot.position);
        if self.fleet.pilot.is_some() {
            self.set_view_pitch(actor);
        }
        self.redraw = true;
        self.tell(msg);
        true
    }
    fn teleport(&mut self, actor: &str, pos: [f64; 3]) {
        self.fleet.pilot = None;
        self.motion = Default::default();
        self.slot.relocate(pos);
        self.spawn_delay = 18;
        move_to(actor, self.slot.position);
    }
    fn mine(&mut self, s: &Sensors, w: &mut World, action: usize, actor: &str) {
        let target = if action == 17 {
            self.cast(s, w, true)
        } else {
            self.aim(s, w)
        };
        let Some(target) = target else {
            return;
        };
        let hit = target.hit;
        let old = target.block.min(28);
        let selected = self.slot.selected;
        if action == 17 {
            if self.slot.creative && old > 0 && old < ITEMS.len() as u16 {
                self.slot.bar[selected] = old;
            } else if let Some(i) = self.slot.bag[..9].iter().position(|slot| slot.item == old) {
                self.slot.selected = i;
            }
            self.redraw = true;
            return;
        }
        let placing = action == 16;
        let pos = if placing { hit.before() } else { hit.cell };
        if target.ship.is_none() && !w.grid.contains(pos) {
            return;
        }
        let item = if placing {
            self.slot.stack(selected).item
        } else {
            0
        };
        if placing && target.ship.is_some() && item == 28 {
            self.warn("Water needs a fixed surface. Place it on land.");
            return;
        }
        if placing && (item == 0 || self.placement(w, target).is_none()) {
            return;
        }
        if self.waiting() {
            return;
        }
        let mut next = self.slot.clone();
        if !next.creative {
            if placing {
                let stack = &mut next.bag[selected];
                if stack.count == 0 {
                    return;
                }
                stack.count -= 1;
                if stack.count == 0 {
                    *stack = Stack::default();
                }
            } else if !next.give(old, 1) {
                self.warn("Pack full. Free a slot first.");
                return;
            }
        }
        if let Some(room) = &mut self.room
            && room.guest()
        {
            let (body, before) = target
                .ship
                .map_or_else(|| (0, w.grid.get(pos)), |i| self.fleet.body(i, pos));
            room.request(body, pos, before, item, next.bag);
            return;
        }
        let changed = if let Some(i) = target.ship {
            match self.fleet.edit(w, i, pos, item) {
                Ok(changed) => changed,
                Err(msg) => {
                    self.warn(msg);
                    return;
                }
            }
        } else if item == 0 && fleet::solid(old) {
            match self.fleet.dig(w, pos) {
                Ok(changed) => changed,
                Err(msg) => {
                    self.warn(msg);
                    return;
                }
            }
        } else if w.grid.set(pos, item) {
            w.touch(pos, pos);
            true
        } else {
            false
        };
        if changed {
            self.slot = next;
            self.redraw = true;

            self.sound(actor, if placing { "click" } else { "tap" }, 0.35);
        }
    }
    fn kindle(&mut self, w: &mut World, actor: &str) {
        for i in 0..TOWERS.len() {
            self.light_tower(w, actor, i, self.slot.absolute());
        }
    }
    pub(super) fn light_tower(
        &mut self,
        w: &mut World,
        actor: &str,
        i: usize,
        [px, py, pz]: [f64; 3],
    ) {
        let (name, x, y, z, h) = TOWERS[i];
        if self.slot.fires[i]
            || (px - x as f64).hypot(pz - z as f64) > 6.5
            || (py - y as f64).abs() > 7.
        {
            return;
        }
        if let Some(room) = &mut self.room
            && room.guest()
        {
            room.light(i);
            return;
        }
        let a = cell(x - 1, y + h, z - 1);
        let b = cell(x + 1, y + h + 3, z + 1);
        if w.fill_box(a, b, 7).is_ok() {
            let base = cell(x, y + 3, z);
            w.grid.set(base, 7);
            w.touch(base, b);
            w.touch(a, b);
            self.slot.fires[i] = true;
            self.sound(
                actor,
                if self.slot.fires == [true; 3] {
                    "dawn"
                } else {
                    name
                },
                0.68,
            );
            self.warn(&format!("{name} lit"));
        }
    }
    pub(super) fn play(
        &mut self,
        s: &Sensors,
        pressed: &HashSet<String>,
        w: &mut World,
        host: &Host,
        actor: &str,
    ) -> Result<(), Error> {
        let chord = controls::mode_chord(
            self.prev.contains("f3"),
            pressed.contains(&self.book.binds[19]),
        );
        self.redraw |= self.display.keys(
            self.prev.contains("f3"),
            pressed.contains("f3"),
            chord,
            pressed.contains("f8"),
        );
        if pressed.contains("f5") {
            if self.fleet.pilot.is_some() {
                self.views.piloting = !self.views.piloting;
                self.set_view_pitch(actor);
            } else {
                self.views.walking = !self.views.walking;
            }
            self.redraw = true;
        }
        if chord {
            self.set_mode(actor, !self.slot.creative);
        }
        let tap = |i: usize| pressed.contains(&self.book.binds[i]);
        if pressed.contains("escape") || tap(18) {
            self.enter(Pause);
            return Ok(());
        }
        if tap(7) && self.waiting() {
            self.warn("Waiting for the host to confirm your edit.");
            return Ok(());
        }
        if tap(7) {
            self.enter(Bag);
            return Ok(());
        }
        if tap(11) || tap(12) {
            self.input = if tap(12) { "/".into() } else { String::new() };
            self.history = self.log.len();
            self.enter(Chat);
            return Ok(());
        }
        if self.spawn_delay > 0 {
            controls::show_ghost(None);
            return Ok(());
        }
        {
            let p = self.slot.position;
            if p[1] < -3. || tap(10) {
                self.teleport(actor, HOME.map(f64::from));
                self.sound(actor, "home", 0.6);
                return Ok(());
            }
        }
        let creative = self.slot.creative;
        if creative && self.fleet.pilot.is_none() && tap(4) {
            if s.wall_time - self.jump < 0.35 && s.wall_time >= self.jump {
                self.slot.flying = !self.slot.flying;
                self.jump = -10.;
                self.motion.stop();
                self.note = if self.slot.flying {
                    "Flight on"
                } else {
                    "Flight off"
                }
                .into();
                self.timeout = 1.4;
                self.redraw = true;
            } else {
                self.jump = s.wall_time;
            }
        }
        if creative && (tap(13) || tap(14)) {
            self.slot.speed = if tap(13) {
                self.slot.speed.saturating_sub(1)
            } else {
                (self.slot.speed + 1).min(SPEED.len() - 1)
            };
            self.note = format!("Move speed   {}x", SPEED[self.slot.speed]);
            self.timeout = 1.6;
            self.redraw = true;
        }
        let speed = if creative { SPEED[self.slot.speed] } else { 1. };
        let held = |i: usize| self.prev.contains(&self.book.binds[i]);
        let side = held(3) as i32 - held(2) as i32;
        let forward = held(0) as i32 - held(1) as i32;
        let flying = self.fleet.pilot.is_some() || creative && self.slot.flying;
        let centre = [0, 1, 2].map(|i| self.slot.position[i] - w.origin[i]);
        let water_cell = [0, 1, 2].map(|i| centre[i].floor() as i32 + self.slot.shift[i]);
        let swimming = !flying
            && self
                .levels
                .at(&w.grid, water_cell)
                .is_some_and(|wet| centre[1].fract() <= wet.height);
        let crouch = !flying && !swimming && held(6);
        self.clipped = self.slot.flying && self.book.noclip;
        let k = if flying {
            speed * if held(5) { 19. } else { 11. }
        } else if swimming {
            4.8
        } else if crouch || self.motion.height() < 1.75 {
            2.6 * speed
        } else if held(5) {
            10. * speed
        } else {
            6.2 * speed
        };
        let [dx, _, dz] = s.camera.forward;
        let h =
            k / dx.hypot(dz).max(0.001) / ((side * side + forward * forward) as f32).sqrt().max(1.);
        let up = if !flying && !swimming {
            0.
        } else if held(4) {
            k
        } else if held(6) {
            -k
        } else if swimming {
            -0.7
        } else {
            0.
        };
        let mut input = motion::Input {
            dt: self.tick,
            speed,
            flying,
            swimming,
            noclip: self.clipped,
            jump: tap(4),
            held: held(4),
            crouch,
            leap: None,
            wish: [
                (dx * forward as f32 - dz * side as f32) * h,
                up,
                (dz * forward as f32 + dx * side as f32) * h,
            ],
        };
        for n in 1..=9 {
            if pressed.contains(&n.to_string()) {
                self.slot.selected = n - 1;
                self.redraw = true;
            }
        }
        let leap = tap(9);
        let use_fire = tap(8);
        let pick = tap(17);
        // A held click must not place a second source above the first one.
        let pail = self.slot.stack(self.slot.selected).item == 28;
        let action = if pick {
            Some(17)
        } else if held(15) && (!pail || tap(15)) {
            Some(15)
        } else if held(16) && (!pail || tap(16)) {
            Some(16)
        } else {
            None
        };
        let fast = held(5);
        let use_helm = tap(16)
            && self.aim(s, w).is_some_and(|target| {
                target.is_helm() && target.ship == self.fleet.aboard(self.slot.position)
            });
        if (use_fire || use_helm) && self.helm(actor) {
            controls::show_ghost(None);
            return Ok(());
        }
        if self.fleet.pilot.is_some() {
            if let Some(room) = &mut self.room
                && room.guest()
            {
                room.steer.2 = [side as f32, up / k, forward as f32];
                room.steer.3 = fast;
            } else if self.fleet.drive(
                w,
                &mut self.slot,
                self.tick,
                [side as f32, up / k, forward as f32],
                fast,
            ) && self.timeout <= 0.
            {
                self.note = "Flight path blocked".into();
                self.timeout = 1.;
                self.redraw = true;
            }
        }
        if self.block_delay <= 0.
            && let Some(action) = action
        {
            self.mine(s, w, action, actor);
            self.block_delay = if creative { 0.14 } else { 0.28 };
        }
        if action.is_none() {
            self.block_delay = 0.;
        }
        let stack = self.slot.stack(self.slot.selected);
        let ghost = (self.display.hud()
            && self.book.preview
            && stack.item != 0
            && (creative || stack.count > 0))
            .then(|| self.aim(s, w).and_then(|t| self.placement(w, t)))
            .flatten();
        controls::show_ghost(ghost);
        if let Some(at) = self.fleet.pilot_position() {
            self.slot.position = at;
            self.slot.rebase();
            move_to(actor, self.slot.position);
            return self.auto_save(host, w);
        }
        if use_fire {
            self.kindle(w, actor);
        }
        let lit = self.slot.fires.iter().filter(|on| **on).count();
        if leap && lit > 0 && self.cooldown <= 0. && !self.slot.flying {
            let [dx, _, dz] = s.camera.forward;
            let h = 7. + lit as f32 * 2.;
            input.leap = Some([dx * h, 12. + 3. * lit as f32, dz * h]);
            self.cooldown = 3.;
            self.sound(actor, "home", 0.4);
            self.redraw = true;
        }
        let start = self.motion.camera_anchor(self.slot.position);
        self.fleet
            .step(w, &mut self.motion, &mut self.slot.position, input);
        self.slot.rebase();
        let anchor = self.motion.camera_anchor(self.slot.position);
        if start != anchor {
            move_to(actor, anchor);
        }
        self.auto_save(host, w)
    }
    fn auto_save(&mut self, host: &Host, w: &World) -> Result<(), Error> {
        if self.autosave <= 0. {
            self.autosave = 60.;
            self.save(host, w)?;
        }
        Ok(())
    }
    pub(super) fn catalog(&self) -> Vec<u16> {
        (1..ITEMS.len() as u16)
            .filter(|&n| {
                let group = match n {
                    1..=6 | 15..=18 | 27..=28 => 1,
                    7 | 11..=14 | 23..=26 => 3,
                    _ => 2,
                };
                (self.category == 0 || self.category == group)
                    && ITEMS[n as usize].contains(&self.search.to_lowercase())
            })
            .collect()
    }
    fn back(&mut self) {
        self.note.clear();
        self.enter(match self.screen {
            Keys => Options,
            Options if self.active.is_some() => Pause,
            Options | Worlds => Title,
            New if self.active.is_some() => Pause,
            New => Worlds,
            Title => Title,
            _ => Screen::Game,
        })
    }
    pub(super) fn menu(
        &mut self,
        s: &Sensors,
        pressed: &HashSet<String>,
        action: Option<usize>,
        w: &mut World,
        host: &Host,
        actor: &str,
    ) -> Result<(), Error> {
        let enter = pressed.contains("enter");
        let escape = pressed.contains("escape");
        if self.keybind.is_some() && action.is_some() {
            self.keybind = None;
        }
        if let Some(i) = self.keybind {
            if escape {
                self.keybind = None;
                self.redraw = true
            } else if let Some(k) = pressed.iter().find(|k| {
                !matches!(
                    k.as_str(),
                    "enter" | "mouse left" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
                )
            }) {
                if let Some(other) = self.book.binds.iter().position(|b| b == k) {
                    self.book.binds.swap(i, other);
                } else {
                    self.book.binds[i] = k.clone();
                }
                self.keybind = None;
                self.redraw = true;
            }
            return Ok(());
        }
        if escape || action == Some(47) {
            self.back();
            return Ok(());
        }
        let a = action.unwrap_or(100);
        if action.is_some() {
            self.sound(actor, "click", 0.25);
            self.redraw = true;
        }
        match self.screen {
            Title => match a {
                0 => self.enter(Worlds),
                1 => self.enter(Options),
                2 if !self.book.worlds.is_empty() => self.open(
                    host,
                    w,
                    self.book.recent.min(self.book.worlds.len() - 1),
                    actor,
                )?,
                _ if enter => self.enter(Worlds),
                _ => (),
            },
            Worlds => match a {
                0 if !self.bad_save => {
                    self.draft.clear();
                    self.seed.clear();
                    self.mode = false;
                    self.enter(New);
                }
                1..=5 => {
                    let i = self.page * 5 + a - 1;
                    if i < self.book.worlds.len() {
                        self.open(host, w, i, actor)?;
                    }
                }
                6 => self.page = self.page.saturating_sub(1),
                7 if (self.page + 1) * 5 < self.book.worlds.len() => self.page += 1,
                _ => (),
            },
            New => {
                if let Some(v) = text(s, "worldname") {
                    self.draft = v
                }
                if let Some(v) = text(s, "seed") {
                    self.seed = v
                }
                if a == 1 || a == 2 {
                    self.mode = a == 2;
                }
                if a == 0 || enter {
                    if self.active.is_some() {
                        self.save(host, w)?;
                    }
                    self.open(host, w, self.book.worlds.len(), actor)?;
                }
            }
            Pause => match a {
                0 => self.back(),
                1 => self.enter(Options),
                3 if !w.worldgen.foothills() => {
                    self.draft.clear();
                    self.seed = self.slot.seed.to_string();
                    self.mode = self.slot.creative;
                    self.enter(New);
                }
                2 if self.room.is_some() => self.back(),
                2 => {
                    self.save(host, w)?;
                    self.fleet.clear(w)?;
                    self.active = None;
                    self.options(w, actor);
                    move_to(actor, HOME);
                    self.enter(Title);
                }
                _ if pressed.contains(&self.book.binds[18]) => self.back(),
                _ => (),
            },
            Options => {
                match a {
                    0 => self.book.fov = self.book.fov.saturating_sub(5).max(50),
                    1 => self.book.fov = (self.book.fov + 5).min(105),
                    2 => self.book.distance = (self.book.distance - 4).max(4),
                    3 => {
                        self.book.distance =
                            (self.book.distance + 4).min(super::horizon::MAX_RADIUS)
                    }
                    4 => self.book.volume = self.book.volume.saturating_sub(10),
                    5 => self.book.volume = (self.book.volume + 10).min(100),
                    6 => self.book.guide = !self.book.guide,
                    7 => self.book.crosshair = !self.book.crosshair,
                    8 => self.enter(Keys),
                    _ => (),
                }
                if action.is_some() {
                    self.options(w, actor);
                }
            }
            Keys => match a {
                0..=19 => self.keybind = Some(a),
                20 => self.book.binds = Book::default().binds,
                _ => (),
            },
            Bag => {
                if s.ui_focus.is_empty() && pressed.contains(&self.book.binds[7]) {
                    self.back();
                    return Ok(());
                }
                if self.slot.creative {
                    if let Some(search) = text(s, "search")
                        && self.search != search
                    {
                        self.search = search;
                        self.redraw = true;
                    }
                    match a {
                        0..=27 => {
                            if let Some(&n) = self.catalog().get(a) {
                                self.slot.bar[self.slot.selected] = n;
                            }
                        }
                        28..=36 => self.slot.selected = a - 28,
                        37..=40 => self.category = a - 37,
                        41 => {
                            self.search.clear();
                            emit(Effect::SetUiProp {
                                id: "search".into(),
                                prop: blockloom_engine::blockloom_core::ui::UiProp::Value,
                                value: blockloom_engine::blockloom_core::value::Evaluated::Text(
                                    String::new(),
                                ),
                            });
                        }
                        42 => self.slot.bar[self.slot.selected] = 0,
                        43 => self.book.preview = !self.book.preview,
                        44 => self.book.noclip = !self.book.noclip,
                        45 => self.set_mode(actor, false),
                        _ => (),
                    }
                    for i in 1..=9 {
                        if pressed.contains(&i.to_string()) {
                            self.slot.selected = i - 1;
                            self.redraw = true;
                        }
                    }
                } else if (44..=46).contains(&a) {
                    self.picked = None;
                    if self.slot.craft(a - 44) {
                        self.sound(actor, "tap", 0.42);
                    } else {
                        self.warn("Check your supplies and free space.");
                    }
                } else if a == 43
                    && let Some(src) = self.picked
                    && self.slot.bag[src].count >= 2
                {
                    if let Some(dst) = self.slot.bag.iter().position(|s| s.item == 0) {
                        let stack = self.slot.bag[src];
                        self.slot.bag[dst] = Stack {
                            item: stack.item,
                            count: stack.count / 2,
                        };
                        self.slot.bag[src].count -= stack.count / 2;
                        self.picked = None;
                    } else {
                        self.warn("No empty slot for a split stack.");
                    }
                } else if a < 36 {
                    if let Some(src) = self.picked.take() {
                        self.slot.combine(src, a);
                    } else if self.slot.bag[a].count > 0 {
                        self.picked = Some(a);
                    }
                }
            }
            Chat => {
                if let Some(v) = text(s, "message") {
                    self.input = v;
                }
                if enter || a == 0 {
                    let line = std::mem::take(&mut self.input);
                    self.enter(Screen::Game);
                    self.command(host, w, actor, &line)?;
                } else if pressed.contains("up arrow") || pressed.contains("down arrow") {
                    self.history = if pressed.contains("up arrow") {
                        self.history.saturating_sub(1)
                    } else {
                        (self.history + 1).min(self.log.len())
                    };
                    self.input = self.log.get(self.history).cloned().unwrap_or_default();
                    self.redraw = true;
                }
            }
            _ => (),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survival_pack_transactions() {
        let mut s = Slot::default();
        assert!(s.give(1, 56));
        assert_eq!(s.bag[0].count, 64);
        assert_eq!(s.bag[3].count, 8);
        s.combine(0, 3);
        assert_eq!(s.bag[0].count, 8);
        assert_eq!(s.bag[3].count, 64);
        assert!(s.craft(1));
        assert_eq!(s.bag[0].count, 6);
        assert_eq!(s.bag[4].item, 8);
        assert_eq!(s.bag[4].count, 2);
        s.bag.fill(Stack { item: 1, count: 64 });
        let full = s.bag.clone();
        assert!(!s.give(1, 1));
        assert!(!s.craft(1));
        assert!(!s.craft(2));
        assert!(s.bag == full);
    }
    #[test]
    fn creative_inventory_is_separate() {
        let mut game = Game::default();
        let pack = game.slot.bag.clone();
        game.slot.creative = true;
        game.search = "OPPe".into();
        assert_eq!(game.catalog(), [26]);
        game.category = 1;
        assert!(game.catalog().is_empty());
        game.slot.bar[0] = 26;
        assert_eq!(game.slot.stack(0).item, 26);
        game.slot.creative = false;
        assert_eq!(game.slot.stack(0).item, 1);
        assert!(game.slot.bag == pack);
    }
    #[test]
    fn old_options_upgrade_and_stay_readable() {
        let mut old = Book::default();
        old.binds.truncate(LEGACY_BINDS);
        old.binds.swap(5, 6);
        let mut v = json!(old);
        for key in ["more_binds", "preview", "noclip"] {
            v.as_object_mut().unwrap().remove(key);
        }
        let mut book: Book = serde_json_from(v).unwrap();
        assert!(book.preview && !book.noclip);
        assert!(book.upgrade());
        assert_eq!(book.binds, Book::default().binds);
        assert_eq!(
            (book.binds[5].as_str(), book.binds[6].as_str()),
            ("control", "shift")
        );
        // Older builds still find exactly 19 binds.
        let saved = book.saved();
        assert_eq!(saved["binds"].as_array().unwrap().len(), LEGACY_BINDS);
        let mut again: Book = serde_json_from(saved).unwrap();
        assert!(again.upgrade());
        assert_eq!(again.binds, book.binds);
        // A deliberate Shift sprint survives the next load.
        book.binds.swap(5, 6);
        book.noclip = true;
        let mut kept: Book = serde_json_from(book.saved()).unwrap();
        assert!(kept.upgrade());
        assert_eq!(kept.binds[5], "shift");
        assert!(kept.noclip);
        let mut bad = Book::default();
        bad.binds.truncate(3);
        assert!(!bad.upgrade());
        let mut fresh = Book::default();
        assert!(fresh.upgrade());
        let unique: HashSet<_> = fresh.binds.iter().collect();
        assert_eq!(unique.len(), BINDS.len());
    }
    #[test]
    fn speed_reaches_20x_and_old_indexes_hold() {
        assert_eq!(SPEED[..7], [0.25, 0.5, 1., 1.5, 2., 3., 4.]);
        assert_eq!(SPEED[SPEED.len() - 1], 20.);
        assert!(SPEED.windows(2).all(|w| w[0] < w[1]));
    }
    #[test]
    fn mode_swap_lands_on_foot() {
        let mut game = Game::default();
        game.slot.creative = true;
        game.slot.flying = true;
        game.set_mode("nobody", !game.slot.creative);
        assert!(!game.slot.creative && !game.slot.flying);
        assert_eq!(game.note, "Survival mode");
        game.set_mode("nobody", true);
        assert!(game.slot.creative && !game.slot.flying);
        assert_eq!(game.book.binds[19], "f4");
        assert!(controls::mode_chord(true, true));
    }
    #[test]
    fn floating_origin_preserves_fractional_coordinates() {
        let mut slot = Slot::default();
        let point = [-999999999.25, 1515.5, 133333374.75];
        slot.relocate(point);
        assert_eq!(slot.absolute(), point);
        slot.position[0] += 3500.;
        let moved = slot.absolute();
        slot.rebase();
        assert!(slot.position[0].abs() <= 3072.);
        assert_eq!(slot.absolute(), moved);
    }
    #[test]
    fn player_round_trip() {
        let mut slot = Slot {
            creative: true,
            flying: true,
            seed: -1,
            position: [87., 131., -276.],
            speed: 11,
            ..Default::default()
        };
        slot.fires[1] = true;
        assert!(slot.give(19, 13));
        let value = json!(slot);
        let after: Slot = serde_json_from(value.clone()).unwrap();
        assert_eq!(value, json!(after));
    }
}
