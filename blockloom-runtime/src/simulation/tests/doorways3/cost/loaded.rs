//! Equal, opposite impulses into a lattice of independent 64:1 contacts.
use super::*;
use crate::doorways3::Doorways3;

const LOAD: f32 = 0.25;
const RATIO: f32 = 64.;

fn scene(count: usize, mapped: bool) -> (App, Quat, Vec<(String, String)>) {
    let (mut project, frame) = oblique::scene(mapped.then_some([17., 37., -11.]));
    let mut pairs = Vec::new();
    for i in 0..count {
        let y = ((i / 8) as f32 - 3.5) * 0.23;
        let z = ((i % 8) as f32 - 3.5) * 0.23;
        let a = format!("ball{i}");
        let b = format!("stop{i}");
        let mut ball = cuboid(&a, [-0.04, y, z], [0.16; 3], BodyKind::Dynamic);
        ball.components.set_visual(Visual::Sphere {
            radius: 0.08,
            color: "#ffffff".into(),
        });
        let center = frame.transform_point(Vec3::new(0.11, y, z));
        let mut stop = cuboid(&b, center.to_array(), [0.14; 3], BodyKind::Dynamic);
        let (x, y, z) = frame.rotation.to_euler(EulerRot::XYZ);
        stop.components.placement_mut().rotation = [x, y, z].map(f32::to_degrees);
        for (mut actor, mass) in [(ball, 1.), (stop, RATIO)] {
            actor.components.set_physics(Physics {
                mass: Some(mass),
                lock_rotation: true,
                ..actor.physics()
            });
            project.add_actor(actor);
        }
        pairs.push((a, b));
    }
    let mut app = oblique::impact(project);
    app.init_resource::<Interval>().add_systems(
        FixedUpdate,
        (
            start_step
                .after(crate::world::SimulationSet)
                .before(crate::doorways3::sync),
            end_step.after(rp::PhysicsSet::Writeback),
        ),
    );
    (app, frame.rotation, pairs)
}

#[test]
#[ignore = "measure all awake contact pairs in native release"]
fn loaded_pairs_match_the_unfolded_impulse_at_scale() {
    for count in [1, 16, 64] {
        for mapped in [false, true] {
            let (mut app, rotation, pairs) = scene(count, mapped);
            let mut samples = Vec::new();
            let mut whole = Vec::new();
            let mut worst = 0_f32;
            for step in 0..544 {
                for (a, b) in &pairs {
                    launch(&mut app, a, Vec3::X * LOAD);
                    launch(&mut app, b, rotation * Vec3::NEG_X * (LOAD / RATIO));
                }
                let time = Instant::now();
                app.update();
                let tick = time.elapsed().as_secs_f64() * 1e6;
                let elapsed = app
                    .world_mut()
                    .resource_mut::<Interval>()
                    .sample
                    .take()
                    .unwrap();
                if step >= 32 {
                    samples.push(elapsed);
                    whole.push(tick);
                }
                let doors = app.world().resource::<Doorways3>();
                assert_eq!(doors.stopped, None);
                assert!(doors.receipts.is_empty());
                if mapped {
                    assert_eq!(doors.contacts.current.len(), count);
                    assert_eq!(doors.impulses.len(), count);
                    assert_eq!(doors.accepted_intervals.len(), 1);
                }
                for (a, b) in &pairs {
                    let first = speed(&app, a).linear;
                    let second = rotation.inverse() * speed(&app, b).linear;
                    worst = worst.max(first.length()).max(RATIO * second.length());
                    if mapped {
                        let (a, b) = (id(&app, a), id(&app, b));
                        let impulse = doors.impulses[&(a.min(b), a.max(b))];
                        worst = worst.max((impulse - LOAD).abs());
                    }
                    assert!(
                        worst < 0.0001,
                        "pair {a} {b}, step {step}, mapped {mapped}, residual {worst}"
                    );
                }
            }
            for (label, values) in [("physics", &mut samples), ("whole", &mut whole)] {
                values.sort_by(f64::total_cmp);
                eprintln!(
                    "{count} loaded pairs, mapped {mapped}, residual {worst} N s, {label} us p50 {:.1} p95 {:.1} p99 {:.1} peak {:.1}",
                    values[255], values[486], values[506], values[511]
                );
            }
        }
    }
}
