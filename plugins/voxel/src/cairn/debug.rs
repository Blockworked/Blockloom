//! In-game diagnostics and display shortcuts.
use super::*;

#[derive(Default)]
pub(super) struct Display {
    stage: u8,
    debug: bool,
    pending: bool,
}
impl Display {
    pub(super) fn hud(&self) -> bool {
        self.stage == 0
    }
    pub(super) fn hand(&self) -> bool {
        self.stage != 2
    }
    pub(super) fn debug(&self) -> bool {
        self.debug && self.hud()
    }
    pub(super) fn cancel(&mut self) {
        self.pending = false;
    }

    // Wait for release so using the mode chord never flashes the overlay.
    pub(super) fn keys(&mut self, down: bool, tap: bool, chord: bool, cycle: bool) -> bool {
        if tap {
            self.pending = true;
        }
        if chord {
            self.cancel();
        }
        let toggle = !down && self.pending;
        if toggle {
            self.debug = !self.debug;
            self.cancel();
        }
        if cycle {
            self.stage = (self.stage + 1) % 3;
        }
        toggle || cycle
    }
}

impl Game {
    pub(super) fn diagnostics(&self, s: &Sensors, w: &World) -> Vec<String> {
        let (width, height, frame) = FRAME.get();
        let [x, y, z] = self.slot.absolute();
        let y = y - f64::from(self.motion.height()) / 2.;
        let [bx, by, bz] = [x, y, z].map(|a| a.floor() as i32);
        let chunk = [0, 1, 2].map(|i| ([bx, by, bz][i] - w.origin[i] as i32).div_euclid(32));
        let [vx, vy, vz] = if self.fleet.pilot.is_some() {
            self.fleet.velocity(self.tick)
        } else {
            self.motion.velocity()
        };
        let [dx, dy, dz] = s.camera.forward;
        let facing = if dx.abs() > dz.abs() {
            if dx > 0. { "East (+X)" } else { "West (-X)" }
        } else if dz > 0. {
            "South (+Z)"
        } else {
            "North (-Z)"
        };
        let pitch = -dy.clamp(-1., 1.).asin().to_degrees();
        let yaw = (-dx).atan2(dz).to_degrees();
        let (live, queued) = horizon::counts();
        let target = self.aim(s, w).map_or_else(
            || "Target    None".to_owned(),
            |hit| {
                let name = ITEMS[hit.block.min(28) as usize];
                if let Some(i) = hit.ship {
                    let [x, y, z] = hit.hit.cell;
                    return format!(
                        "Target    {}    {name}  ({x}, {y}, {z})",
                        self.fleet.name(i)
                    );
                }
                let [a, b, c] = [0, 1, 2].map(|i| hit.hit.cell[i] + w.origin[i] as i32);
                format!("Target    {name}  ({a}, {b}, {c})")
            },
        );
        let biome = if by >= 1024 {
            crate::worldgen::sky::name(
                crate::worldgen::seed32(w.seed),
                bx - w.origin[0] as i32,
                bz - w.origin[2] as i32,
            )
        } else if w.worldgen.ranges() {
            crate::worldgen::ranges::biome(
                crate::worldgen::seed32(w.seed),
                bx - w.origin[0] as i32,
                bz - w.origin[2] as i32,
                w.worldgen.foothills(),
            )
        } else {
            "Legacy valley"
        };
        let t = (self.slot.hour * 60.) as i32;
        let mode = if self.slot.creative {
            "Creative"
        } else {
            "Survival"
        };
        let state = if self.fleet.pilot.is_some() {
            "Piloting"
        } else if self.clipped {
            "Noclip"
        } else if self.slot.flying {
            "Flying"
        } else if self.motion.grounded() {
            "Grounded"
        } else {
            "Airborne"
        };
        vec![
            format!(
                "Cairnlight   {:.0} FPS   {:.1} ms   {width} x {height}",
                1. / frame.max(1e-6),
                frame * 1000.
            ),
            format!(
                "Seed      {}    {:02}:{:02}    {mode}",
                self.slot.seed,
                t / 60,
                t % 60
            ),
            format!("XYZ       {x:.2}   {y:.2}   {z:.2}"),
            format!("Block     {bx}   {by}   {bz}"),
            format!("Biome     {biome}"),
            format!("Chunk     {}   {}   {}", chunk[0], chunk[1], chunk[2]),
            format!("Facing    {facing}   ({yaw:.1}, {pitch:.1})"),
            format!("Motion    {state}   {:.1} m/s   Y {vy:.1}", vx.hypot(vz)),
            format!(
                "Terrain   {live} tiles   {queued} pending   R {}",
                self.book.distance
            ),
            target,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chord_consumes_release_and_f8_restores_overlay() {
        let mut display = Display::default();
        assert!(!display.keys(true, true, false, false));
        assert!(!display.keys(true, false, true, false));
        assert!(!display.keys(false, false, false, false));
        assert!(!display.debug());
        display.keys(true, true, false, false);
        assert!(display.keys(false, false, false, false));
        assert!(display.debug());
        for (hud, hand) in [(false, true), (false, false), (true, true)] {
            assert!(display.keys(false, false, false, true));
            assert_eq!(
                (display.hud(), display.hand(), display.debug()),
                (hud, hand, hud)
            );
        }
    }
}
