//! Native CPU timings. The real cloth drawing updates mesh assets without a GPU.
use super::*;
use crate::cloth::render::{DrawFor, Sheet, draw};
use bevy::ecs::schedule::SingleThreadedExecutor;
use std::time::Instant;

const WARMUP: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Scene {
    Empty,
    Static,
    Live,
}

fn rail_z(tick: u64) -> f32 {
    0.06 * (std::f32::consts::TAU * (tick % 120) as f32 / 120.).sin()
}

fn move_rail(engine: NonSend<Engine>, mut poses: Query<&mut Transform>) {
    poses
        .get_mut(engine.entities["rail"])
        .unwrap()
        .translation
        .z = rail_z(engine.contact_ticks + 1);
}

#[derive(Resource, Default)]
struct PhysicsTime {
    start: Option<Instant>,
    sample: Option<f64>,
}

fn begin(mut time: ResMut<PhysicsTime>) {
    assert!(time.start.replace(Instant::now()).is_none());
}

fn end(mut time: ResMut<PhysicsTime>) {
    let us = time.start.take().unwrap().elapsed().as_secs_f64() * 1e6;
    assert!(time.sample.replace(us).is_none());
}

fn scene(kind: Scene, count: usize, side: u32) -> (App, Schedule, Vec<String>) {
    let mut p = Project::starter("Curtain load", Mode::ThreeD);
    p.physics.stamp();
    p.world.fixed_rate = 60.;
    p.world.gravity = [0., -9.81, 0.];
    p.actors.clear();
    let mut rail = Actor::blank("Rail", Mode::ThreeD);
    rail.id = "rail".into();
    p.add_actor(rail);
    let mut spec = DeformableSurface {
        target: "rail".into(),
        wind: [0., 0., 2.],
        grid: [side; 2],
        ..default()
    };
    spec.pins = spec.top();
    let mut names = Vec::new();
    if kind != Scene::Empty {
        for i in 0..count {
            let mut actor = curtain(spec.clone());
            actor.id = format!("cloth{i}");
            actor.components.placement_mut().position[0] = 1.25 * i as f32;
            names.push(p.add_actor(actor));
        }
    }
    let mut app = play(p);
    app.init_asset::<StandardMaterial>()
        .init_asset::<Image>()
        .init_resource::<PhysicsTime>()
        .add_systems(
            FixedUpdate,
            (
                move_rail
                    .after(SimStep::Animation)
                    .before(SimStep::ClearEffects),
                begin
                    .after(crate::world::SimulationSet)
                    .before(crate::doorways3::sync),
                end.after(rp::PhysicsSet::Writeback),
            ),
        );
    // Headless runs have no camera or visibility propagation.
    for name in &names {
        let owner = who(&app, name);
        app.world_mut()
            .entity_mut(owner)
            .insert(InheritedVisibility::VISIBLE);
    }
    let mut drawing = Schedule::default();
    drawing.set_executor(SingleThreadedExecutor::new());
    drawing.add_systems(draw);
    drawing.run(app.world_mut());
    if kind == Scene::Static {
        // Bake exactly the same mesh, material and actor poses before the first physics tick.
        let mut sheets = app.world_mut().query_filtered::<Entity, With<DrawFor>>();
        let baked = sheets.iter(app.world()).collect::<Vec<_>>();
        assert_eq!(baked.len(), count);
        for entity in baked {
            app.world_mut().entity_mut(entity).remove::<DrawFor>();
        }
        for name in &names {
            let owner = who(&app, name);
            app.world_mut().entity_mut(owner).remove::<Surface>();
        }
    }
    (app, drawing, names)
}

// Only attributes rewritten by grid::deform. GPU staging and driver traffic are unmeasured.
fn mesh_bytes(app: &mut App, kind: Scene, expected: usize, vertices: usize) -> usize {
    let mut sheets = app.world_mut().query_filtered::<&Mesh3d, With<Sheet>>();
    let assets = app.world().resource::<Assets<Mesh>>();
    let tick = app.world().non_send::<Engine>().contact_ticks;
    let [a, b] = match kind {
        Scene::Live => [rail_z(tick - 1), rail_z(tick)],
        _ => [0.; 2],
    };
    assert_eq!(sheets.iter(app.world()).count(), expected);
    let mut bytes = 0;
    for handle in sheets.iter(app.world()) {
        let mesh = assets.get(&handle.0).unwrap();
        assert_eq!(mesh.count_vertices(), vertices);
        let z = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap()[0][2];
        assert!((a.min(b) - 1e-4..=a.max(b) + 1e-4).contains(&z));
        for attribute in [
            Mesh::ATTRIBUTE_POSITION,
            Mesh::ATTRIBUTE_NORMAL,
            Mesh::ATTRIBUTE_TANGENT,
        ] {
            bytes += mesh.attribute(attribute).unwrap().get_bytes().len();
        }
    }
    if kind == Scene::Live { bytes } else { 0 }
}

fn resident_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        line.strip_prefix("VmRSS:")?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    })
}

fn tails(mut samples: Vec<f64>) -> [f64; 3] {
    samples.sort_by(f64::total_cmp);
    [50, 95, 99].map(|p| samples[(p * samples.len()).div_ceil(100) - 1])
}

fn measure(kind: Scene, count: usize, side: u32, samples: usize) -> f64 {
    let before = resident_kib();
    let (mut app, mut drawing, names) = scene(kind, count, side);
    let active = if kind == Scene::Live { count } else { 0 };
    let vertices = (side * side) as usize;
    let mut motion = vec![0_f32; active];
    let mut physics = Vec::with_capacity(samples);
    let mut ticks = Vec::with_capacity(samples);
    let mut draws = Vec::with_capacity(samples);
    let mut warm = None;
    for tick in 1..=WARMUP + samples {
        let start = Instant::now();
        app.update();
        let tick_us = start.elapsed().as_secs_f64() * 1e6;
        let start = Instant::now();
        drawing.run(app.world_mut());
        let draw_us = start.elapsed().as_secs_f64() * 1e6;
        let physics_us = app
            .world_mut()
            .resource_mut::<PhysicsTime>()
            .sample
            .take()
            .unwrap();
        if tick > WARMUP {
            ticks.push(tick_us);
            physics.push(physics_us);
            draws.push(draw_us);
        }
        let world = app.world();
        assert_eq!(world.non_send::<Engine>().contact_ticks, tick as u64);
        assert_eq!(world.resource::<Doorways3>().stopped, None);
        let target = rail_z(tick as u64);
        assert!((pose(&app, "rail").translation.z - target).abs() < 1e-5);
        for (name, moved) in names.iter().zip(&mut motion) {
            let f = frame(&app, name);
            assert_eq!(f.tick, tick as u64);
            assert_eq!(f.current.len(), vertices);
            for &pin in &surface(&app, name).spec.pins {
                assert!((f.current[pin as usize].z - target).abs() < 1e-4);
            }
            let tail = side as usize - 1;
            *moved = moved.max(f.current[tail].distance(f.previous[tail]));
        }
        if tick == WARMUP || tick == WARMUP + samples {
            assert_eq!(counts(&mut app), [active; 3]);
            for (_, sheet) in physical(&mut app).soft_bodies.iter() {
                assert!(sheet.is_enabled() && !sheet.is_sleeping());
                assert_eq!(sheet.num_particles(), vertices);
            }
            if tick == WARMUP {
                mesh_bytes(&mut app, kind, names.len(), vertices);
                warm = resident_kib();
                motion.fill(0.);
            }
        }
    }
    let after = resident_kib();
    let bytes = mesh_bytes(&mut app, kind, names.len(), vertices);
    assert!(motion.iter().all(|v| *v > 0.));
    let [p50, p95, p99] = tails(physics);
    let [t50, t95, t99] = tails(ticks);
    let [d50, d95, d99] = tails(draws);
    eprintln!(
        "{kind:?} {count} x {side}x{side}, {active} active, physics us {p50:.1}/{p95:.1}/{p99:.1}, tick us {t50:.1}/{t95:.1}/{t99:.1}, draw us {d50:.1}/{d95:.1}/{d99:.1}, {bytes} logical bytes/changed pose, process RSS KiB {before:?}/{warm:?}/{after:?}"
    );
    p95
}

#[test]
#[ignore = "native timing probe, run alone in release with --ignored --nocapture"]
fn ordinary_curtain_cost() {
    let samples = std::env::var("BLOCKLOOM_CLOTH_SAMPLES")
        .map(|value| value.parse::<usize>().expect("use a positive sample count"))
        .unwrap_or(128);
    assert!(samples > 0);
    eprintln!(
        "60 Hz, {WARMUP} warmup, {samples} samples, p50/p95/p99. Physics spans 3D sync through writeback inside the fixed tick. CPU mesh draw timed separately. RSS before/warm/end."
    );
    for side in [6, 10, 14] {
        for count in [1, 10, 50] {
            let empty = measure(Scene::Empty, count, side, samples);
            let baked = measure(Scene::Static, count, side, samples);
            let live = measure(Scene::Live, count, side, samples);
            eprintln!(
                "{count} x {side}x{side} physics p95 difference vs empty {:.1} us, vs static {:.1} us",
                live - empty,
                live - baked
            );
        }
    }
}
