//! Player collider swept against the authoritative voxel grid.
//! No physics engine or collision mesh, so edits take effect the same frame.

const STAND: f32 = 1.8;
const CROUCH: f32 = 1.2;
const HALF: f32 = 0.36;
// Contact tolerance; stays above f32 spacing for coordinates up to ~16k.
const EPS: f32 = 1e-3;
// Feel matches tools/keeper.py's character motor settings.
const GRAVITY: f32 = 9.81 * 1.55;
const JUMP_HEIGHT: f32 = 1.45;
const JUMP_CUT: f32 = 0.32;
const COYOTE: f32 = 0.13;
const BUFFER: f32 = 0.15;
const GROUND_ACCEL: f32 = 60.;
const GROUND_BRAKE: f32 = 64.;
const AIR_ACCEL: f32 = 18.;
const TERMINAL: f32 = 52.;
const CROUCH_SPEED: f32 = 2.6;
// Height change rate while crouching or standing, in m/s.
const CROUCH_RATE: f32 = 6.;
const FLY_ACCEL: f32 = 40.;
const SWIM_ACCEL: f32 = 12.;
const SWIM_SINK: f32 = 1.;
const MAX_DT: f32 = 0.1;
const EDGE_PROBE: f32 = 0.05;
const UNSTICK_RISE: i32 = 64;

#[derive(Clone, Copy, Default)]
pub(super) struct Input {
    pub dt: f32,
    pub wish: [f32; 3],
    pub speed: f32,
    pub flying: bool,
    pub swimming: bool,
    pub noclip: bool,
    pub jump: bool,
    pub held: bool,
    pub crouch: bool,
    pub leap: Option<[f32; 3]>,
}

#[derive(Default)]
pub(super) struct Motion {
    velocity: [f32; 3],
    drift: [f32; 3],
    // 0 until the first step, read as standing.
    height: f32,
    grounded: bool,
    coyote: f32,
    buffer: f32,
    // Rising from a jump, so releasing jump cuts it.
    rising: bool,
    was_noclip: bool,
}

impl Motion {
    pub(super) fn height(&self) -> f32 {
        if self.height > 0. { self.height } else { STAND }
    }

    pub(super) fn stop(&mut self) {
        *self = Self {
            height: self.height,
            ..Self::default()
        };
    }

    // The first-person actor has a fixed eye offset. Lower it with the box top.
    pub(super) fn camera_anchor(&self, mut centre: [f32; 3]) -> [f32; 3] {
        centre[1] -= (STAND - self.height()) * 0.5;
        centre
    }

    pub(super) fn velocity(&self) -> [f32; 3] {
        [0, 1, 2].map(|i| self.velocity[i] + self.drift[i])
    }

    pub(super) fn grounded(&self) -> bool {
        self.grounded
    }

    pub(super) fn step(
        &mut self,
        position: &mut [f32; 3],
        input: Input,
        solid: impl Fn(i32, i32, i32) -> bool,
    ) {
        self.height = self.height();
        let dt = input.dt.clamp(0., MAX_DT);
        if dt <= 0. {
            return;
        }
        let speed = input.speed.max(1.);

        if input.noclip || input.flying || input.swimming || self.grounded {
            self.drift = [0.; 3];
        }
        if input.noclip {
            self.velocity = input.wish;
            for (p, w) in position.iter_mut().zip(input.wish) {
                *p += w * dt;
            }
            self.grounded = false;
            self.coyote = 0.;
            self.buffer = 0.;
            self.rising = false;
            self.was_noclip = true;
            return;
        }
        if self.was_noclip || overlaps(position, self.height, &solid) {
            self.unstick(position, &solid);
            self.was_noclip = false;
        }

        // Ease height with feet fixed; standing up stops at a ceiling.
        let swimming_or_flying = input.flying || input.swimming;
        let target = if input.crouch && !swimming_or_flying {
            CROUCH
        } else {
            STAND
        };
        let h = self.height;
        if target < h {
            let next = (h - CROUCH_RATE * dt).max(target);
            position[1] -= (h - next) * 0.5;
            self.height = next;
        } else if target > h {
            let want = (target - h).min(CROUCH_RATE * dt);
            let grow = sweep(position, h, 1, want, &solid).max(0.);
            position[1] += grow * 0.5;
            self.height = h + grow;
        }

        if input.jump {
            self.buffer = BUFFER;
        }
        if self.grounded {
            self.coyote = COYOTE;
        }

        let wish = input.wish;
        let v = &mut self.velocity;
        if input.flying {
            approach(v, wish, FLY_ACCEL * speed * dt);
            self.rising = false;
        } else if input.swimming {
            let vy = if wish[1] != 0. { wish[1] } else { -SWIM_SINK };
            approach(v, [wish[0], vy, wish[2]], SWIM_ACCEL * speed * dt);
            self.rising = false;
        } else {
            let mut target = [wish[0], v[1], wish[2]];
            let crouched = self.height < STAND - EPS;
            if crouched && self.grounded {
                let cap = CROUCH_SPEED * speed;
                let len = (target[0] * target[0] + target[2] * target[2]).sqrt();
                if len > cap {
                    target[0] *= cap / len;
                    target[2] *= cap / len;
                }
            }
            let moving = wish[0] != 0. || wish[2] != 0.;
            let rate = match (self.grounded, moving) {
                (true, true) => GROUND_ACCEL,
                (true, false) => GROUND_BRAKE,
                (false, _) => AIR_ACCEL,
            };
            approach(v, target, rate * speed * dt);

            if self.buffer > 0. && self.coyote > 0. {
                v[1] = (2. * GRAVITY * JUMP_HEIGHT).sqrt();
                self.buffer = 0.;
                self.coyote = 0.;
                self.grounded = false;
                self.rising = true;
            }
            if self.rising {
                if v[1] <= 0. {
                    self.rising = false;
                } else if !input.held {
                    v[1] *= JUMP_CUT;
                    self.rising = false;
                }
            }
            v[1] = (v[1] - GRAVITY * dt).max(-TERMINAL);
        }
        if let Some(leap) = input.leap {
            for (v, l) in v.iter_mut().zip(leap) {
                *v += l;
            }
            self.grounded = false;
            self.coyote = 0.;
            self.rising = false;
        }

        // Vertical first, then the larger horizontal axis, so corners slide.
        let was_grounded = self.grounded;
        let dy = (v[1] + self.drift[1]) * dt;
        let my = sweep(position, self.height, 1, dy, &solid);
        position[1] += my;
        self.grounded = my != dy && dy < 0.;
        if self.grounded {
            // A crouch cycle can leave the feet a few ulps inside the support cell.
            let half = self.height * 0.5;
            position[1] = (position[1] - half).round() + half;
        }
        if my != dy {
            self.drift[1] = 0.;
            v[1] = 0.;
            self.rising = false;
        }

        let guard = input.crouch && !swimming_or_flying && was_grounded && self.grounded;
        let order = if v[0].abs() >= v[2].abs() {
            [0, 2]
        } else {
            [2, 0]
        };
        for axis in order {
            let d = (v[axis] + self.drift[axis]) * dt;
            let mut m = sweep(position, self.height, axis, d, &solid);
            if guard && m != 0. {
                m = edge_clamp(position, self.height, axis, m, &solid);
            }
            position[axis] += m;
            if m != d {
                self.drift[axis] = 0.;
                v[axis] = 0.;
            }
        }

        if self.grounded {
            self.drift = [0.; 3];
        }
        self.buffer = (self.buffer - dt).max(0.);
        if !self.grounded {
            self.coyote = (self.coyote - dt).max(0.);
        }
    }

    // Find the nearest free spot: crouch in place, rise, then neighbor columns.
    fn unstick(&mut self, position: &mut [f32; 3], solid: &impl Fn(i32, i32, i32) -> bool) {
        let feet = position[1] - self.height * 0.5;
        if !overlaps(position, self.height, solid) {
            return;
        }
        let crouched = [position[0], feet + CROUCH * 0.5, position[2]];
        if !overlaps(&crouched, CROUCH, solid) {
            *position = crouched;
            self.height = CROUCH;
            return;
        }
        let h = self.height;
        let try_at = |x: f32, k: i32, z: f32| {
            let y = feet.floor() + k as f32 + h * 0.5;
            let p = [x, y, z];
            (!overlaps(&p, h, solid)).then_some(p)
        };
        let (cx, cz) = (position[0].floor() + 0.5, position[2].floor() + 0.5);
        let near = [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)];
        let found = (1..=2)
            .find_map(|k| try_at(position[0], k, position[2]))
            .or_else(|| {
                (0..=2).find_map(|k| {
                    near.iter()
                        .find_map(|&(ox, oz)| try_at(cx + ox, k, cz + oz))
                })
            })
            .or_else(|| (3..=UNSTICK_RISE).find_map(|k| try_at(position[0], k, position[2])));
        if let Some(p) = found {
            *position = p;
            self.velocity = [0.; 3];
        }
    }
}

// Move `v` toward `target` by at most `step`, as one vector.
fn approach(v: &mut [f32; 3], target: [f32; 3], step: f32) {
    let d = [target[0] - v[0], target[1] - v[1], target[2] - v[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    if len <= step || len == 0. {
        *v = target;
    } else {
        let s = step / len;
        for i in 0..3 {
            v[i] += d[i] * s;
        }
    }
}

fn bounds(position: &[f32; 3], height: f32) -> ([f32; 3], [f32; 3]) {
    let half = [HALF, height * 0.5, HALF];
    (
        [
            position[0] - half[0],
            position[1] - half[1],
            position[2] - half[2],
        ],
        [
            position[0] + half[0],
            position[1] + half[1],
            position[2] + half[2],
        ],
    )
}

// Cells a span overlaps, ignoring faces it only touches.
fn cells(min: f32, max: f32) -> (i32, i32) {
    ((min + EPS).floor() as i32, (max - EPS).floor() as i32)
}

fn overlaps(position: &[f32; 3], height: f32, solid: &impl Fn(i32, i32, i32) -> bool) -> bool {
    let (min, max) = bounds(position, height);
    let (x0, x1) = cells(min[0], max[0]);
    let (y0, y1) = cells(min[1], max[1]);
    let (z0, z1) = cells(min[2], max[2]);
    (x0..=x1).any(|x| (y0..=y1).any(|y| (z0..=z1).any(|z| solid(x, y, z))))
}

// Any solid cell in the box's cross-section at `layer` along `axis`.
fn layer_solid(
    min: &[f32; 3],
    max: &[f32; 3],
    axis: usize,
    layer: i32,
    solid: &impl Fn(i32, i32, i32) -> bool,
) -> bool {
    let (b, c) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    let (b0, b1) = cells(min[b], max[b]);
    let (c0, c1) = cells(min[c], max[c]);
    let mut at = [0; 3];
    at[axis] = layer;
    for i in b0..=b1 {
        at[b] = i;
        for j in c0..=c1 {
            at[c] = j;
            if solid(at[0], at[1], at[2]) {
                return true;
            }
        }
    }
    false
}

// How far the box can move by `d` along `axis` before touching a solid cell.
// Walks every layer crossed, so any speed is safe.
fn sweep(
    position: &[f32; 3],
    height: f32,
    axis: usize,
    d: f32,
    solid: &impl Fn(i32, i32, i32) -> bool,
) -> f32 {
    if d == 0. {
        return 0.;
    }
    let (min, max) = bounds(position, height);
    if d > 0. {
        let face = max[axis];
        let first = (face - EPS).ceil() as i32;
        let last = (face + d).ceil() as i32 - 1;
        for layer in first..=last {
            if layer_solid(&min, &max, axis, layer, solid) {
                return (layer as f32 - face).clamp(0., d);
            }
        }
    } else {
        let face = min[axis];
        let first = (face + EPS).floor() as i32 - 1;
        let last = (face + d).floor() as i32;
        for layer in (last..=first).rev() {
            if layer_solid(&min, &max, axis, layer, solid) {
                return ((layer + 1) as f32 - face).clamp(d, 0.);
            }
        }
    }
    d
}

fn supported(position: &[f32; 3], height: f32, solid: &impl Fn(i32, i32, i32) -> bool) -> bool {
    let (min, max) = bounds(position, height);
    let y = (min[1] - EDGE_PROBE).floor() as i32;
    let (x0, x1) = cells(min[0], max[0]);
    let (z0, z1) = cells(min[2], max[2]);
    (x0..=x1).any(|x| (z0..=z1).any(|z| solid(x, y, z)))
}

// Shorten a crouched move so the feet keep support, like sneaking at a ledge.
fn edge_clamp(
    position: &[f32; 3],
    height: f32,
    axis: usize,
    mut m: f32,
    solid: &impl Fn(i32, i32, i32) -> bool,
) -> f32 {
    if !supported(position, height, solid) {
        return m;
    }
    let mut p = *position;
    loop {
        p[axis] = position[axis] + m;
        if supported(&p, height, solid) {
            return m;
        }
        if m.abs() <= EDGE_PROBE {
            return 0.;
        }
        m -= EDGE_PROBE * m.signum();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    const DT: f32 = 1. / 60.;

    fn floor(_: i32, y: i32, _: i32) -> bool {
        y < 0
    }

    fn walk(x: f32, z: f32) -> Input {
        Input {
            dt: DT,
            wish: [x, 0., z],
            speed: 1.,
            ..Default::default()
        }
    }

    fn standing() -> [f32; 3] {
        [0.5, STAND * 0.5, 0.5]
    }

    fn run(
        m: &mut Motion,
        p: &mut [f32; 3],
        input: Input,
        frames: usize,
        solid: impl Fn(i32, i32, i32) -> bool,
    ) {
        for _ in 0..frames {
            m.step(p, input, &solid);
        }
    }

    #[test]
    fn walking_on_flat_ground() {
        let (mut m, mut p) = (Motion::default(), standing());
        run(&mut m, &mut p, walk(6.2, 0.), 60, floor);
        assert!(m.grounded());
        assert!((p[1] - 0.9).abs() < 1e-4, "{p:?}");
        assert!(p[0] > 5.5 && p[0] < 6.7, "{p:?}");
        run(&mut m, &mut p, walk(0., 0.), 30, floor);
        assert_eq!(m.velocity()[0], 0.);
    }

    #[test]
    fn stepping_off_a_ledge_falls() {
        let world = |x: i32, y: i32, _: i32| y < 0 && x < 2;
        let (mut m, mut p) = (Motion::default(), standing());
        run(&mut m, &mut p, walk(6.2, 0.), 60, world);
        assert!(!m.grounded());
        assert!(p[1] < 0., "{p:?}");
    }

    #[test]
    fn coyote_jump_after_leaving_ledge() {
        let world = |x: i32, y: i32, _: i32| y < 0 && x < 1;
        let (mut m, mut p) = (Motion::default(), [-2.5, 0.9, 0.5]);
        // Run until the box fully clears the ledge, then jump within coyote time.
        while p[0] - HALF <= 1. {
            m.step(&mut p, walk(6.2, 0.), world);
        }
        run(&mut m, &mut p, walk(6.2, 0.), 3, world);
        assert!(!m.grounded() && m.velocity()[1] < 0.);
        let jump = Input {
            jump: true,
            held: true,
            ..walk(6.2, 0.)
        };
        m.step(&mut p, jump, world);
        assert!(m.velocity()[1] > 5., "{:?}", m.velocity());
    }

    #[test]
    fn buffered_jump_fires_on_landing() {
        let (mut m, mut p) = (Motion::default(), [0.5, 1.0, 0.5]);
        let jump = Input {
            jump: true,
            held: true,
            ..walk(0., 0.)
        };
        m.step(&mut p, jump, floor);
        assert!(m.velocity()[1] <= 0.);
        let hold = Input {
            held: true,
            ..walk(0., 0.)
        };
        let mut launched = false;
        for _ in 0..12 {
            m.step(&mut p, hold, floor);
            launched |= m.velocity()[1] > 5.;
        }
        assert!(launched);
    }

    #[test]
    fn jump_height_and_cut() {
        let (mut m, mut p) = (Motion::default(), standing());
        m.step(&mut p, walk(0., 0.), floor);
        let mut top: f32 = 0.;
        let jump = Input {
            jump: true,
            held: true,
            ..walk(0., 0.)
        };
        m.step(&mut p, jump, floor);
        for _ in 0..60 {
            m.step(
                &mut p,
                Input {
                    held: true,
                    ..walk(0., 0.)
                },
                floor,
            );
            top = top.max(p[1] - 0.9);
        }
        assert!((top - JUMP_HEIGHT).abs() < 0.15, "{top}");

        let (mut m, mut p) = (Motion::default(), standing());
        m.step(&mut p, walk(0., 0.), floor);
        m.step(&mut p, jump, floor);
        let mut short: f32 = 0.;
        for _ in 0..60 {
            m.step(&mut p, walk(0., 0.), floor);
            short = short.max(p[1] - 0.9);
        }
        assert!(short < top * 0.5, "{short} vs {top}");
    }

    #[test]
    fn grazing_a_wall_face_does_not_snag() {
        // Wall of cells at z = 1 alongside the path; player's face touches z = 1.
        let world = |_: i32, y: i32, z: i32| y < 0 || (z == 1 && (0..3).contains(&y));
        let (mut m, mut p) = (Motion::default(), [0.5, 0.9, 1. - HALF]);
        run(&mut m, &mut p, walk(6.2, 0.), 60, world);
        assert!(p[0] > 5., "{p:?}");
        assert!((p[2] - (1. - HALF)).abs() < 1e-4);
    }

    #[test]
    fn diagonal_into_pillar_corner_slides() {
        let world = |x: i32, y: i32, z: i32| y < 0 || (x == 2 && z == 2 && y < 3);
        let (mut m, mut p) = (Motion::default(), [1.5, 0.9, 1.2]);
        run(&mut m, &mut p, walk(4.4, 4.4), 60, world);
        let (min, max) = bounds(&p, m.height());
        let inside = max[0] > 2. + EPS && min[0] < 3. && max[2] > 2. + EPS && min[2] < 3.;
        assert!(!inside, "{p:?}");
        assert!(p[0] > 3. || p[2] > 3., "should slide past, {p:?}");
    }

    #[test]
    fn crouch_holds_at_ledge() {
        let world = |x: i32, y: i32, _: i32| y < 0 && x < 2;
        let (mut m, mut p) = (Motion::default(), standing());
        let crouch = Input {
            crouch: true,
            ..walk(2.6, 0.)
        };
        run(&mut m, &mut p, crouch, 180, world);
        assert!(m.grounded());
        assert!(m.camera_anchor(p)[1] + 0.68 < CROUCH);
        assert!((m.height() - CROUCH).abs() < 1e-4);
        assert!(p[0] - HALF < 2. && p[0] - HALF > 1.8, "{p:?}");
        assert!(
            (p[1] - (CROUCH * 0.5)).abs() < 1e-4,
            "feet stay on floor, {p:?}"
        );
    }

    #[test]
    fn crouch_returns_to_the_same_block_above_the_floor() {
        let (mut m, mut p) = (Motion::default(), [0.5, 54.9, -1.5]);
        let floor = |_: i32, y: i32, _: i32| y < 54;
        let idle = walk(0., 0.);
        run(
            &mut m,
            &mut p,
            Input {
                crouch: true,
                ..idle
            },
            20,
            floor,
        );
        run(&mut m, &mut p, idle, 20, floor);
        assert_eq!((p[1] - m.height() * 0.5).floor(), 54.);
    }

    #[test]
    fn standing_up_stops_at_ceiling() {
        // Mid-jump, crouched, feet at 0.5 under a ceiling at y = 2.
        let world = |_: i32, y: i32, _: i32| !(0..2).contains(&y);
        let mut m = Motion {
            height: CROUCH,
            ..Default::default()
        };
        let mut p = [0.5, 0.5 + CROUCH * 0.5, 0.5];
        m.step(&mut p, walk(0., 0.), world);
        let (min, max) = bounds(&p, m.height());
        assert!(max[1] <= 2. + 1e-4 && min[1] >= 0. - 1e-4, "{p:?}");
        run(&mut m, &mut p, walk(0., 0.), 60, world);
        assert!((m.height() - STAND).abs() < 1e-4);
        assert!((p[1] - 0.9).abs() < 1e-4, "{p:?}");
    }

    #[test]
    fn mining_beside_a_jump_does_not_hitch() {
        let mined = Cell::new(false);
        let world = |x: i32, y: i32, z: i32| y < 0 || (x == 1 && y == 0 && z == 0 && !mined.get());
        let plain = |_: i32, y: i32, _: i32| y < 0;
        let (mut a, mut pa) = (Motion::default(), standing());
        let (mut b, mut pb) = (Motion::default(), standing());
        a.step(&mut pa, walk(0., 0.), &world);
        b.step(&mut pb, walk(0., 0.), plain);
        let jump = Input {
            jump: true,
            held: true,
            ..walk(0., 0.)
        };
        a.step(&mut pa, jump, &world);
        b.step(&mut pb, jump, plain);
        for i in 0..80 {
            if i == 10 {
                mined.set(true);
            }
            let hold = Input {
                held: true,
                ..walk(0., 0.)
            };
            a.step(&mut pa, hold, &world);
            b.step(&mut pb, hold, plain);
            assert!((pa[1] - pb[1]).abs() < 1e-5, "frame {i}: {pa:?} {pb:?}");
        }
        // Mining the block underfoot drops the player at once.
        let under = Cell::new(true);
        let world = |_: i32, y: i32, _: i32| y < -1 || (y == -1 && under.get());
        let (mut m, mut p) = (Motion::default(), standing());
        m.step(&mut p, walk(0., 0.), &world);
        under.set(false);
        m.step(&mut p, walk(0., 0.), &world);
        assert!(!m.grounded() && p[1] < 0.9);
    }

    #[test]
    fn twenty_times_speed_never_tunnels() {
        let world = |x: i32, y: i32, _: i32| y < 0 || x == 10;
        let (mut m, mut p) = (Motion::default(), standing());
        let fast = Input {
            speed: 20.,
            ..walk(200., 0.)
        };
        for _ in 0..120 {
            m.step(&mut p, fast, world);
            assert!(p[0] + HALF <= 10. + 1e-4, "{p:?}");
        }
        assert!((p[0] + HALF - 10.).abs() < 1e-3);

        // Flying diagonally into a one-block-thick wall at 20x, with a long frame.
        let world = |x: i32, _: i32, z: i32| x == 7 || z == 7;
        let (mut m, mut p) = (Motion::default(), [0.5, 3.0, 0.5]);
        let fly = Input {
            dt: 0.1,
            wish: [180., -40., 180.],
            speed: 20.,
            flying: true,
            ..walk(0., 0.)
        };
        for _ in 0..30 {
            m.step(&mut p, fly, world);
            assert!(
                p[0] + HALF <= 7. + 1e-4 && p[2] + HALF <= 7. + 1e-4,
                "{p:?}"
            );
        }
    }

    #[test]
    fn falls_fast_and_lands_exactly() {
        let (mut m, mut p) = (Motion::default(), [0.5, 400., 0.5]);
        run(&mut m, &mut p, walk(0., 0.), 900, floor);
        assert!(m.grounded());
        assert!((p[1] - 0.9).abs() < 1e-3, "{p:?}");
    }

    #[test]
    fn leaving_noclip_inside_rock_frees_the_player() {
        let world = |_: i32, y: i32, _: i32| y < 5;
        let (mut m, mut p) = (Motion::default(), [0.5, 2.0, 0.5]);
        let ghost = Input {
            noclip: true,
            ..walk(0., 0.)
        };
        m.step(&mut p, ghost, world);
        run(&mut m, &mut p, walk(0., 0.), 5, world);
        assert!(!overlaps(&p, m.height(), &world), "{p:?}");
        assert!((p[1] - (5. + 0.9)).abs() < 1e-3, "{p:?}");
        assert!(m.grounded());
    }

    #[test]
    fn leap_launches() {
        let (mut m, mut p) = (Motion::default(), standing());
        m.step(&mut p, walk(0., 0.), floor);
        let leap = Input {
            leap: Some([0., 8., 4.]),
            ..walk(0., 0.)
        };
        m.step(&mut p, leap, floor);
        assert!(!m.grounded() && p[1] > 0.9 && p[2] > 0.5);
    }
}

impl Motion {
    pub(super) fn in_frame(
        &mut self,
        rotation: [f32; 4],
        p: &mut [f32; 3],
        mut input: Input,
        solid: impl Fn(i32, i32, i32) -> bool,
    ) {
        use crate::fracture::rotate;
        self.drift = [0.; 3];
        let [x, y, z, w] = rotation;
        let local = [-x, -y, -z, w];
        self.velocity = rotate(local, self.velocity);
        input.wish = rotate(local, input.wish);
        input.leap = input.leap.map(|v| rotate(local, v));
        self.step(p, input, solid);
        // Keep the sideways component of a tilted deck's launch out of air braking.
        let launch = if !self.grounded {
            rotate(rotation, [0., self.velocity[1], 0.])
        } else {
            [0.; 3]
        };
        self.velocity = rotate(rotation, self.velocity);
        for k in [0, 2] {
            self.drift[k] = launch[k];
            self.velocity[k] -= launch[k];
        }
    }
}

impl Motion {
    pub(super) fn release(&mut self, velocity: [f32; 3]) {
        self.grounded = false;
        for k in 0..3 {
            self.drift[k] += velocity[k];
        }
    }
    // Reconcile displacement against a second grid without ticking gravity twice.
    pub(super) fn clip(
        &mut self,
        from: [f32; 3],
        to: &mut [f32; 3],
        solid: &impl Fn(i32, i32, i32) -> bool,
    ) -> bool {
        let mut p = from;
        let mut hit = false;
        for k in [1, 0, 2] {
            let distance = to[k] - p[k];
            let travel = sweep(&p, self.height(), k, distance, solid);
            if travel != distance {
                if k == 1 {
                    self.grounded = distance < 0.;
                    self.rising = false;
                    if self.grounded {
                        self.drift = [0.; 3];
                    }
                }
                self.velocity[k] = 0.;
                self.drift[k] = 0.;
                to[k] = p[k] + travel;
                hit = true;
            }
            p[k] = to[k];
        }
        hit
    }
    pub(super) fn clip_rotated(
        &mut self,
        from: [f32; 3],
        to: &mut [f32; 3],
        rotation: [f32; 4],
        solid: impl Fn(i32, i32, i32) -> bool,
    ) -> bool {
        use crate::fracture::rotate;
        let [x, y, z, w] = rotation;
        let local = [-x, -y, -z, w];
        self.velocity = rotate(local, self.velocity);
        self.drift = rotate(local, self.drift);
        let hit = self.clip(from, to, &solid);
        self.velocity = rotate(rotation, self.velocity);
        self.drift = rotate(rotation, self.drift);
        hit
    }
}
