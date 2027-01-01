//! The picture's kernel against answers worked out another way, on a real or
//! a software GPU: `cargo test -p blockloom-relativity --test picture -- --ignored`.
//!
//! The reference never uses the river. It takes each pixel's direction to
//! someone holding still with Lorentz's own matrices, and follows the light
//! in Schwarzschild's coordinates with Binet's equation, in fine steps.

#[path = "common/scene.rs"]
mod scene;

use blockloom_plugin_api::compute::{GpuCommand, LoadoutKernel, ReadAs};
use blockloom_plugin_api::schema::Contributions;
use blockloom_plugin_gpu::engine::{ComputeEngine, Report};
use blockloom_relativity::space::light::{path, strength};
use blockloom_relativity::space::river::Space;
use blockloom_relativity::space::vector::{V3, v3};
use blockloom_relativity::space::view::{Answer, Eye, GROUP, KERNEL, pack};
use blockloom_relativity::space::voyage::Act;
use scene::{Flight, Scene};
use serde_json::json;
use std::time::Instant;

struct Gpu(ComputeEngine);

impl Gpu {
    fn open() -> Gpu {
        let instance = wgpu::Instance::default();
        let adapter =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
                .expect("a GPU, or lavapipe");
        println!("on {}", adapter.get_info().name);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
        let schema: Contributions =
            serde_json::from_str(include_str!("../package/schemas/relativity.json")).unwrap();
        let mut engine = ComputeEngine::new(device, queue);
        let errors = engine.set_kernels(&[LoadoutKernel {
            plugin: "p".into(),
            schema: schema.kernels[0].clone(),
            source: std::fs::read_to_string(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/package/kernels/space.wgsl"
            ))
            .unwrap(),
        }]);
        assert!(errors.is_empty(), "{errors:?}");
        Gpu(engine)
    }

    fn words(&mut self, scene: &[f32], eye: &Eye) -> Vec<u32> {
        let words = eye.width * eye.height * 2;
        for command in [
            GpuCommand::Buffer {
                name: "scene".into(),
                words: scene.len() as u32,
            },
            GpuCommand::Write {
                buffer: "scene".into(),
                offset: 0,
                data: scene.iter().map(|v| v.to_bits()).collect(),
            },
            GpuCommand::Buffer {
                name: "pixels".into(),
                words,
            },
            GpuCommand::Dispatch {
                kernel: KERNEL.into(),
                bindings: [("scene", "scene"), ("pixels", "pixels")]
                    .map(|(a, b)| (a.to_string(), b.to_string()))
                    .into(),
                groups: [eye.width.div_ceil(GROUP), eye.height.div_ceil(GROUP), 1],
            },
            GpuCommand::Read {
                buffer: "pixels".into(),
                offset: 0,
                words,
                tag: "t".into(),
                as_type: ReadAs::U32,
            },
        ] {
            self.0.submit("p", command).unwrap();
        }
        loop {
            match self.0.run().pop() {
                Some(Report::Read { words, .. }) => return words,
                Some(Report::Error { message, .. }) => panic!("{message}"),
                None => {}
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn ask(&mut self, flight: &Flight, eye: &Eye, answer: Answer) -> Vec<[f32; 2]> {
        let near = vec![false; flight.setup.places.len()];
        let scene = pack(&flight.setup, &flight.voyage.state, eye, &near, answer);
        let words = self.words(&scene, eye);
        words
            .chunks(2)
            .map(|w| [w[0], w[1]].map(f32::from_bits))
            .collect()
    }
}

/// `v` as a four-vector (time first, signal speed 1) seen by someone going
/// at `b`.
fn boosted(k: [f64; 4], b: V3) -> [f64; 4] {
    let b2 = b.dot(b);
    if b2 == 0.0 {
        return k;
    }
    let g = 1.0 / (1.0 - b2).sqrt();
    let x = v3(k[1], k[2], k[3]);
    let along = b.dot(x);
    let space = x + b * ((g - 1.0) * along / b2 - g * k[0]);
    [g * (k[0] - along), space.0[0], space.0[1], space.0[2]]
}

/// Where a pixel's light came from far away, and its shift, or `None` from
/// the dark. `x` in hole sizes, `v` the eye's velocity past someone still.
fn reference(x: V3, v: V3, look: V3) -> (Option<(V3, f64)>, f64) {
    let r = x.length();
    // The ship's axes are those of someone who fell from rest far away,
    // boosted once more, so light goes by way of them to the still one.
    let out = x * (1.0 / r);
    let stretch = 1.0 / (1.0 - v.dot(v)).sqrt();
    let still_past_faller = out * (1.0 / r).sqrt();
    let u = boosted(
        [
            stretch,
            v.0[0] * stretch,
            v.0[1] * stretch,
            v.0[2] * stretch,
        ],
        -still_past_faller,
    );
    let ship_past_faller = v3(u[1], u[2], u[3]) * (1.0 / u[0]);
    let aboard = [1.0, -look.0[0], -look.0[1], -look.0[2]];
    let k = boosted(boosted(aboard, -ship_past_faller), still_past_faller);
    let toward = v3(-k[1], -k[2], -k[3]) * (1.0 / k[0]);
    let e = x * (1.0 / r);
    let cos = toward.dot(e);
    let side = (toward - e * cos).unit().unwrap_or_else(|| e.square());
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let still = (1.0 - 1.0 / r).sqrt();
    let reach = r * sin / still;
    let shift = 1.0 / (k[0] * still);
    if sin < 1e-9 {
        return ((cos > 0.0).then_some((e, shift)), reach);
    }
    // u'' = 1.5 u^2 - u, with u' from the angle it sets out at.
    let (mut u, mut w) = (1.0 / r, -cos / sin * still / r);
    let h = 2e-3;
    let bend = |u: f64| 1.5 * u * u - u;
    for n in 0..40_000 {
        let (k1, l1) = (w, bend(u));
        let (k2, l2) = (w + h / 2.0 * l1, bend(u + h / 2.0 * k1));
        let (k3, l3) = (w + h / 2.0 * l2, bend(u + h / 2.0 * k2));
        let (k4, l4) = (w + h * l3, bend(u + h * k3));
        let next = u + h / 6.0 * (k1 + 2.0 * (k2 + k3) + k4);
        if next >= 1.0 {
            return (None, reach);
        }
        if next <= 0.0 {
            // Far away within this step: near enough straight there.
            let round = (f64::from(n) + u / (u - next)) * h;
            return (Some((e * round.cos() + side * round.sin(), shift)), reach);
        }
        (u, w) = (next, w + h / 6.0 * (l1 + 2.0 * (l2 + l3) + l4));
    }
    (None, reach)
}

fn pixel_way(eye: &Eye, i: usize) -> V3 {
    let (x, y) = (i % eye.width as usize, i / eye.width as usize);
    let right = eye.forward.cross(eye.up).unit().unwrap();
    let up = right.cross(eye.forward);
    let high = (eye.fov.to_radians() / 2.0).tan();
    let wide = high * f64::from(eye.width) / f64::from(eye.height);
    let a = (x as f64 + 0.5) / f64::from(eye.width) * 2.0 - 1.0;
    let b = (y as f64 + 0.5) / f64::from(eye.height) * 2.0 - 1.0;
    (eye.forward + right * (wide * a) - up * (high * b))
        .unit()
        .unwrap()
}

fn lone_ship(at: [f64; 3], going: V3) -> Flight {
    let [x, y, z] = going.0;
    Flight::new(&Scene::hole().ship(at, json!({"going_x": x, "going_y": y, "going_z": z})))
}

#[test]
#[ignore = "needs a GPU or lavapipe"]
fn the_bent_sky_is_where_an_independent_solution_has_it() {
    let mut gpu = Gpu::open();
    let edge = 27f64.sqrt() / 2.0;
    println!("   r  going            pixels  dark  worst off  usual off  worst shift off");
    for r in [1.1f64, 1.5, 2.0, 4.0, 10.0, 20.0] {
        // Still, falling in, going round, and going out with a sideways part.
        for v in [
            V3::ZERO,
            v3(-(1.0f64 / r).sqrt(), 0.0, 0.0),
            v3(0.0, 0.0, 0.8),
            v3(0.5, 0.4, -0.3),
        ] {
            let flight = lone_ship([12.0 * r, 0.0, 0.0], v * 25.0);
            let ship = flight.voyage.state.ship.unwrap();
            let (mut pixels, mut darks) = (0, 0);
            let (mut offs, mut shifts) = (vec![], 0.0f64);
            for forward in [v3(-1.0, 0.1, 0.0), v3(0.2, 0.0, -1.0), v3(1.0, 0.3, 0.2)] {
                let eye = Eye {
                    x: ship.x,
                    p: ship.p,
                    forward: forward.unit().unwrap(),
                    up: v3(0.0, 1.0, 0.0),
                    fov: 100.0,
                    width: 24,
                    height: 24,
                };
                let ways = gpu.ask(&flight, &eye, Answer::Way);
                let hits = gpu.ask(&flight, &eye, Answer::WayAndHit);
                let times = gpu.ask(&flight, &eye, Answer::ShiftAndTime);
                for i in 0..ways.len() {
                    let look = pixel_way(&eye, i);
                    let (want, reach) = reference(ship.x * (1.0 / 12.0), v, look);
                    // Right at the edge of the dark no step is fine enough.
                    if (reach / edge - 1.0).abs() < 0.004 {
                        continue;
                    }
                    pixels += 1;
                    let dark = hits[i][1] == 1.0;
                    assert_eq!(
                        dark,
                        want.is_none(),
                        "r {r}, {v:?}, pixel {i}, reach {reach}"
                    );
                    let Some((way, shift)) = want else {
                        darks += 1;
                        continue;
                    };
                    let got = v3(ways[i][0].into(), ways[i][1].into(), hits[i][0].into());
                    offs.push((got - way).length());
                    shifts = shifts.max((f64::from(times[i][0]) / shift - 1.0).abs());
                }
            }
            offs.sort_by(f64::total_cmp);
            let (worst, usual) = (offs[offs.len() - 1], offs[offs.len() / 2]);
            println!(
                "{r:>4} ({:>5.2} {:>5.2} {:>5.2}) {pixels:>5} {darks:>5}  {worst:.2e}   {usual:.2e}   {shifts:.2e}",
                v.0[0], v.0[1], v.0[2]
            );
            assert!(worst < 0.02 && usual < 1e-3, "{worst} {usual}");
            assert!(shifts < 1e-3, "{shifts}");
        }
    }
}

/// The shadow's half width for someone holding still (Synge 1966, as in
/// Perlick and Tsupko, arXiv 2105.07101, eq. 20) and the same turned by
/// aberration for someone falling.
#[test]
#[ignore = "needs a GPU or lavapipe"]
fn the_shadow_is_as_wide_as_the_formula_says() {
    let mut gpu = Gpu::open();
    for r in [1.001f64, 1.2, 2.0, 5.0, 20.0] {
        for falls in [false, true] {
            if r < 1.01 && !falls {
                // Nearly all of the sky is dark there.
                continue;
            }
            let v = if falls { (1.0 / r).sqrt() } else { 0.0 };
            let sin = 27f64.sqrt() / 2.0 * (1.0 - 1.0 / r).sqrt() / r;
            let still = if r < 1.5 {
                std::f64::consts::PI - sin.asin()
            } else {
                sin.asin()
            };
            // Going toward it at `v`: cos' = (cos - v) / (1 - v cos), for the
            // angle from the way one goes, and light comes the other way.
            let cos = (still.cos() + v) / (1.0 + v * still.cos());
            let want = cos.acos().to_degrees();
            let flight = lone_ship([12.0 * r, 0.0, 0.0], V3::ZERO);
            let ship = flight.voyage.state.ship.unwrap();
            // A thin strip from the middle of it outward.
            let mut got = 0.0;
            for turn in 0..4 {
                let side = f64::from(turn) * 45.0 + 22.5;
                let (sin, cos) = side.to_radians().sin_cos();
                let eye = Eye {
                    x: ship.x,
                    // From rest far off it floats along with the river.
                    p: if falls { V3::ZERO } else { ship.p },
                    forward: v3(-cos, 0.0, sin),
                    up: v3(0.0, 1.0, 0.0),
                    fov: 0.05,
                    width: 1800,
                    height: 1,
                };
                // 45 degrees wide and one pixel high.
                let eye = Eye {
                    fov: 2.0 * ((22.5f64.to_radians().tan()) / 1800.0).atan().to_degrees(),
                    ..eye
                };
                let hits = gpu.ask(&flight, &eye, Answer::WayAndHit);
                for (i, hit) in hits.iter().enumerate() {
                    if hit[1] == 1.0 {
                        let cos = pixel_way(&eye, i).dot(v3(-1.0, 0.0, 0.0));
                        got = f64::max(got, cos.clamp(-1.0, 1.0).acos().to_degrees());
                    }
                }
            }
            println!("r {r}, falls {falls}: {got:.3} degrees, formula {want:.3}");
            assert!((got - want).abs() < 0.08, "{got} {want}");
        }
    }
}

/// Small things, so their own size blurs nothing.
fn lamp_scene(size: f64) -> Scene {
    Scene::hole()
        .ship([30.0, 0.0, 0.0], json!({"thrust": 200}))
        .place("Lamp", [-200.0, 20.0, 60.0], json!({}))
        .add(
            "bulb",
            "sight",
            [-200.0, 20.0, 60.0],
            json!({"on": "lamp", "wide": size, "high": size, "deep": size, "blink": 4, "lit": 0.5}),
        )
        .place("Moon", [0.0, 0.0, 90.0], json!({"moves": "circles"}))
        .add(
            "rock",
            "sight",
            [0.0, 0.0, 90.0],
            json!({"on": "moon", "wide": size, "high": size, "deep": size}),
        )
        .place("Probe", [60.0, 0.0, -20.0], json!({"moves": "falls"}))
        .add(
            "can",
            "sight",
            [60.0, 0.0, -20.0],
            json!({"on": "probe", "wide": size, "high": size, "deep": size}),
        )
}

/// Looks straight at where a place's light comes from, and reads its clock,
/// its shift and its delay off the middle of it.
#[test]
#[ignore = "needs a GPU or lavapipe"]
fn what_is_seen_is_as_old_and_as_shifted_as_its_light() {
    let mut gpu = Gpu::open();
    let mut flight = Flight::new(&lamp_scene(0.3));
    for step in 0..6 {
        flight.seconds(1.0);
        let (setup, state) = (&flight.setup, &flight.voyage.state);
        let ship = state.ship.unwrap();
        for place in 0..3 {
            let (left, spot, way) = state.light_at(setup, place, ship.x, state.t, None).unwrap();
            // The way it comes, aboard.
            let p = ship.p * (1.0 / 25.0);
            let stretch = setup.space.stretch(ship.p);
            let k = boosted(
                [
                    way.comes.length(),
                    way.comes.0[0],
                    way.comes.0[1],
                    way.comes.0[2],
                ],
                p * (1.0 / stretch),
            );
            let forward = v3(-k[1], -k[2], -k[3]).unit().unwrap();
            let eye = Eye {
                x: ship.x,
                p: ship.p,
                forward,
                up: forward.square(),
                fov: 0.02,
                width: 9,
                height: 9,
            };
            let hit = gpu.ask(&flight, &eye, Answer::WayAndHit)[40][1];
            // Sights go by their actors' names: bulb, can, rock.
            let sight = setup.sights.iter().position(|s| s.on == place).unwrap();
            assert_eq!(
                hit,
                2.0 + sight as f32,
                "{} at {step}",
                setup.places[place].name
            );
            let [shift, own] = gpu.ask(&flight, &eye, Answer::ShiftAndClock)[40];
            let time = gpu.ask(&flight, &eye, Answer::ShiftAndTime)[40][1];
            let theirs = setup.space.momentum(spot.x, spot.v).unwrap();
            let want = strength(&setup.space, ship.p, way.comes)
                / strength(&setup.space, theirs, way.leaves);
            let now = state.own(setup, place + 1).unwrap();
            println!(
                "{} after {} s: shift {shift:.4} ({want:.4}), {:.3} s old ({:.3}), clock {:.3} ({:.3})",
                setup.places[place].name,
                step + 1,
                time * 12.0 / 25.0,
                state.t - left,
                f64::from(own) + now,
                spot.own
            );
            // The near side of a ball is a little nearer.
            let near = 0.2 / 25.0;
            assert!(
                (f64::from(shift) / want - 1.0).abs() < 0.003,
                "{shift} {want}"
            );
            assert!((f64::from(time) * 12.0 / 25.0 - (state.t - left)).abs() < 2.0 * near);
            assert!((f64::from(own) + now - spot.own).abs() < 2.0 * near);
        }
    }
}

/// Falling in where something fell before, at most its old light is there.
#[test]
#[ignore = "needs a GPU or lavapipe"]
fn what_went_in_is_not_left_behind_at_the_edge() {
    let mut gpu = Gpu::open();
    let scene = Scene::hole()
        .ship([60.0, 0.0, 0.0], json!({}))
        .place("Probe", [40.0, 0.0, 0.5], json!({"moves": "falls"}))
        .add(
            "can",
            "sight",
            [40.0, 0.0, 0.5],
            json!({"on": "probe", "wide": 3, "high": 3, "deep": 3}),
        );
    let mut flight = Flight::new(&scene);
    flight.act(Act::Coast);
    flight.until(30.0, |f| f.voyage.state.over.is_some());
    let state = &flight.voyage.state;
    let (ship, probe) = (state.ship.unwrap(), state.falls[0].unwrap());
    let since = state.t - probe.t;
    assert!(since > 0.5, "{since}");
    for way in [-1.0, 1.0] {
        let eye = Eye {
            x: ship.x * 1.001,
            p: ship.p,
            forward: v3(way, 0.0, 0.0),
            up: v3(0.0, 1.0, 0.0),
            fov: 120.0,
            width: 64,
            height: 64,
        };
        let hits = gpu.ask(&flight, &eye, Answer::WayAndHit);
        let times = gpu.ask(&flight, &eye, Answer::ShiftAndTime);
        let ages: Vec<f64> = (hits.iter().zip(&times))
            .filter(|(hit, _)| hit[1] >= 2.0)
            .map(|(_, time)| f64::from(time[1]) * 12.0 / 25.0)
            .collect();
        println!("{way}: {} pixels of it, {since:.2} s after", ages.len());
        assert!(ages.iter().all(|age| *age > since - 0.1), "{ages:?}");
    }
}

#[test]
#[ignore = "needs a GPU or lavapipe"]
fn flat_space_is_plain_sight_late_and_aberrated() {
    let mut gpu = Gpu::open();
    let scene = Scene::flat(25.0)
        .ship([0.0; 3], json!({"going_z": -15}))
        .place("Far", [0.0, 0.0, -100.0], json!({"known": 3}))
        .add(
            "ball",
            "sight",
            [0.0, 0.0, -100.0],
            json!({"on": "far", "wide": 4, "high": 4, "deep": 4}),
        );
    let mut flight = Flight::new(&scene);
    flight.act(Act::Coast);
    let eye = |f: &Flight| Eye {
        x: f.voyage.state.ship.unwrap().x,
        p: f.voyage.state.ship.unwrap().p,
        forward: v3(0.0, 0.0, -1.0),
        up: v3(0.0, 1.0, 0.0),
        fov: 60.0,
        width: 65,
        height: 65,
    };
    let middle = 32 * 65 + 32;
    let look = eye(&flight);
    // Dead ahead at 0.6: twice as quick.
    let [shift, _] = gpu.ask(&flight, &look, Answer::ShiftAndTime)[middle];
    assert!((shift - 2.0).abs() < 1e-5, "{shift}");
    let shifts = gpu.ask(&flight, &look, Answer::ShiftAndTime);
    let ways = gpu.ask(&flight, &look, Answer::Way);
    let zs = gpu.ask(&flight, &look, Answer::WayAndHit);
    for i in 0..shifts.len() {
        let k = {
            let w = pixel_way(&look, i);
            boosted([1.0, -w.0[0], -w.0[1], -w.0[2]], v3(0.0, 0.0, 0.6))
        };
        if zs[i][1] == 0.0 {
            let got = v3(ways[i][0].into(), ways[i][1].into(), zs[i][0].into());
            let want = v3(-k[1], -k[2], -k[3]).unit().unwrap();
            assert!((got - want).length() < 1e-5);
            assert!((f64::from(shifts[i][0]) * k[0] - 1.0).abs() < 1e-5);
        }
    }
    // Its light takes 4 s and the record starts 3 s before: not known yet,
    // and drawn as unknown rather than left out or made up.
    let dull = |word: u32| red(word) < 0.3;
    let near = [false];
    let picture = |gpu: &mut Gpu, f: &Flight| {
        let e = eye(f);
        gpu.words(
            &pack(&f.setup, &f.voyage.state, &e, &near, Answer::Picture),
            &e,
        )[middle]
    };
    assert!(dull(picture(&mut gpu, &flight)));
    flight.seconds(0.8);
    assert!(
        !dull(picture(&mut gpu, &flight)),
        "{:?}",
        picture(&mut gpu, &flight)
    );
}

/// The red of a packed pixel.
fn red(word: u32) -> f32 {
    (word & 511) as f32 * 2f32.powi((word >> 27) as i32 - 24)
}

/// A lamp that blinks on its own clock, seen blinking when its light says.
#[test]
#[ignore = "needs a GPU or lavapipe"]
fn a_known_blinking_comes_when_its_light_does() {
    let mut gpu = Gpu::open();
    let mut flight = Flight::new(&lamp_scene(0.3));
    let mut turned = 0;
    let mut last = None;
    for _ in 0..90 {
        flight.steps(6);
        let (setup, state) = (&flight.setup, &flight.voyage.state);
        let ship = state.ship.unwrap();
        let way = path(&setup.space, setup.places[0].at, ship.x).unwrap();
        let k = boosted(
            [
                way.comes.length(),
                way.comes.0[0],
                way.comes.0[1],
                way.comes.0[2],
            ],
            ship.p * (1.0 / 25.0 / setup.space.stretch(ship.p)),
        );
        let forward = v3(-k[1], -k[2], -k[3]).unit().unwrap();
        let eye = Eye {
            x: ship.x,
            p: ship.p,
            forward,
            up: forward.square(),
            fov: 0.02,
            width: 8,
            height: 8,
        };
        let scene = pack(setup, state, &eye, &[false; 3], Answer::Picture);
        let bright = red(gpu.words(&scene, &eye)[36]);
        // What the lamp's clock read as this light left: lit for the first
        // half of every 4 s. Near a change the ball's own size blurs it.
        let own = state.seen[0].unwrap().own;
        let part = own.rem_euclid(4.0);
        if [0.0, 2.0, 4.0].iter().any(|e| (part - e).abs() < 0.15) {
            continue;
        }
        assert_eq!(bright > 0.2, part < 2.0, "{bright} at {own}");
        if last.is_some_and(|l| l != (part < 2.0)) {
            turned += 1;
        }
        last = Some(part < 2.0);
    }
    assert!(turned >= 3, "{turned}");
}

#[test]
#[ignore = "needs a GPU or lavapipe"]
fn how_long_a_picture_takes() {
    let mut gpu = Gpu::open();
    let mut flight = Flight::new(&lamp_scene(3.0));
    flight.seconds(5.0);
    for rows in [180, 360] {
        let ship = flight.voyage.state.ship.unwrap();
        let eye = Eye {
            x: ship.x,
            p: ship.p,
            forward: v3(-1.0, 0.0, 0.0),
            up: v3(0.0, 1.0, 0.0),
            fov: 70.0,
            width: rows * 16 / 9,
            height: rows,
        };
        let scene = pack(
            &flight.setup,
            &flight.voyage.state,
            &eye,
            &[false; 3],
            Answer::Picture,
        );
        gpu.words(&scene, &eye);
        let began = Instant::now();
        for _ in 0..5 {
            gpu.words(&scene, &eye);
        }
        println!(
            "{} by {rows}: {:.1} ms",
            eye.width,
            began.elapsed().as_secs_f64() * 200.0
        );
    }
    let _ = Space::flat(1.0);
}
