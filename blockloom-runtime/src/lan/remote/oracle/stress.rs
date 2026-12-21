//! Moving supports and blockers while the client changes display rates.

use super::*;
use bevy::time::TimeUpdateStrategy;
use blockloom_core::vm::Effect;

fn tick_at(app: &mut App, hz: u32, keys: Keys) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1. / hz as f64,
    )));
    keys.play(app);
}

fn put(app: &mut App, actor: &str, t: Transform) {
    let w = app.world_mut();
    let entity = w.non_send::<Engine>().entities[actor];
    w.entity_mut(entity)
        .insert((t, GlobalTransform::from(t), PhysicsPose(t)));
}

fn transform(app: &App, actor: &str) -> Transform {
    let w = app.world();
    w.get::<Transform>(w.non_send::<Engine>().entities[actor])
        .copied()
        .unwrap()
}

fn smooth(t: f32) -> f32 {
    let x = t.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

fn sail(mode: Mode, rtt: u64, loss: f64) {
    let u = mode.units_per_metre();
    let (project, id) = course(mode, 1);
    let deck = project
        .actors
        .iter()
        .find(|a| a.name == "Ledge")
        .unwrap()
        .id
        .clone();
    let (mut authority, mut host, mut guest, mut pace) = paired(project, rtt, loss);
    guest.add_systems(Update, crate::world::interpolate_poses);
    let base = transform(&host, &deck);
    let offset = drawn(&host, &id) - base.translation;
    let mut slip = [0f32; 2];
    let mut peak = 0f32;
    let mut heights = [0f32; 2];
    let mut anchor = [Vec3::ZERO; 2];
    let mut jump = [0f32; 2];
    let mut updates = [0; 3];
    let start = prediction(&guest).latest_tick();
    for i in 0..420 {
        pace();
        let phase = i as f32;
        let mut t = base;
        let rise = smooth(phase / 90.) - smooth((phase - 90.) / 90.);
        t.translation.y += 0.6 * u * rise;
        let travel = smooth((phase - 180.) / 120.);
        t.translation.x += travel * u;
        if mode == Mode::ThreeD {
            t.rotation = Quat::from_rotation_y(travel * 0.18);
        }
        if i < 330 {
            put(&mut host, &deck, t);
        }
        if i == 330 {
            let target = t.translation + Vec3::X * (0.65 * u);
            host.world_mut()
                .resource_mut::<crate::engine::PendingEffects>()
                .0
                .push(Effect::GoTo {
                    actor: deck.clone(),
                    position: target.to_array(),
                });
        }
        authority.scope(|| Keys::default().play(&mut host));
        let band = (i / 60) % 3;
        let hz = [30, 60, 120][band];
        if hz == 30 && i % 2 == 0 {
            continue;
        }
        for _ in 0..(hz / 60).max(1) {
            let before = drawn(&guest, &id);
            tick_at(&mut guest, hz, Keys::default());
            let after = drawn(&guest, &id);
            peak = peak.max(after.distance(before) / u);
            if i < 300 && after.distance(before) > u * 1e-5 {
                updates[band] += 1;
            }
        }
        for (j, app) in [&host, &guest].into_iter().enumerate() {
            let rider = drawn(app, &id);
            let platform = transform(app, &deck);
            let expected = platform.translation + platform.rotation * offset;
            if i < 330 {
                slip[j] = slip[j].max(rider.distance(expected) / u);
                heights[j] = heights[j].max((rider.y - base.translation.y - offset.y) / u);
                anchor[j] = rider;
            } else {
                jump[j] = jump[j].max(rider.distance(anchor[j]) / u);
            }
        }
    }
    for app in [&host, &guest] {
        let landed = transform(app, &deck);
        assert!(((landed.translation.x - base.translation.x) / u - 1.65).abs() < 0.001);
        if mode == Mode::ThreeD {
            assert!(landed.rotation.angle_between(Quat::from_rotation_y(0.18)) < 0.001);
        }
    }
    let steps = prediction(&guest).latest_tick() - start;
    eprintln!(
        "deck {mode:?} {rtt}/{loss} slip={slip:?} heights={heights:?} peak={peak} teleport={jump:?} updates={updates:?} ticks={steps}"
    );
    assert!(steps.abs_diff(420) <= 1);
    assert!(updates[0] >= 45 && updates[1] >= 95 && updates[2] >= 90);
    assert!(heights.iter().all(|h| (*h - 0.6).abs() < 0.06));
    assert!(slip[0] < 0.05 && slip[1] < 0.08 && peak < 0.1);
    assert!(jump.iter().all(|j| *j < 0.01));
    assert!(drawn(&guest, &id).distance(drawn(&host, &id)) < u * 0.001);
}

#[test]
#[ignore = "real-time deck and variable refresh matrix"]
fn support_stress_matrix() {
    for group in Impairment::matrix().collect::<Vec<_>>().chunks(3) {
        std::thread::scope(|scope| {
            for &(rtt, loss) in group {
                for mode in [Mode::TwoD, Mode::ThreeD] {
                    scope.spawn(move || sail(mode, rtt, loss));
                }
            }
        });
    }
}

fn encounter(mode: Mode, rtt: u64, loss: f64, player: bool) {
    let (mut project, id) = course(mode, 1);
    let u = mode.units_per_metre();
    let other = if player {
        let (second, who) = course(mode, 0);
        let mut actor = second.actors.iter().find(|a| a.id == who).unwrap().clone();
        actor.name = "Host".into();
        actor.components.placement_mut().position[0] = 3.5 * u;
        project.active_scene_mut().add_actor(actor)
    } else {
        let beam = project
            .actors
            .iter()
            .find(|a| a.name == "Beam")
            .unwrap()
            .id
            .clone();
        project
            .active_scene_mut()
            .actor_mut(&beam)
            .unwrap()
            .components
            .placement_mut()
            .position[0] = 3.5 * u;
        beam
    };
    let (mut authority, mut host, mut guest, mut pace) = paired(project, rtt, loss);
    let base = transform(&host, &other);
    let mut closest = [f32::INFINITY; 2];
    let mut peak = 0f32;
    let mut blocked = [0.; 2];
    let mut correction = 0f32;
    for i in 0..245 {
        pace();
        let before = drawn(&guest, &id);
        Keys {
            x: if (20..185).contains(&i) { 1. } else { 0. },
            ..Default::default()
        }
        .play(&mut guest);
        peak = peak.max(drawn(&guest, &id).distance(before) / u);
        correction = correction.max(prediction(&guest).correction.unwrap_or_default() / u);
        if !player {
            let mut t = base;
            t.translation.x += u * smooth((i as f32 - 85.) / 65.);
            put(&mut host, &other, t);
        }
        authority.scope(|| {
            Keys {
                x: if player && (20..46).contains(&i) {
                    -1.
                } else {
                    0.
                },
                ..Default::default()
            }
            .play(&mut host)
        });
        for (j, app) in [&host, &guest].into_iter().enumerate() {
            let x = drawn(app, &id).x / u;
            let gap = drawn(app, &other) - drawn(app, &id);
            let distance = if player {
                Vec2::new(gap.x, gap.z).length() / u
            } else {
                gap.x / u
            };
            closest[j] = closest[j].min(distance);
            if i == 80 {
                blocked[j] = x;
            }
        }
    }
    let end = drawn(&host, &id).x / u;
    let separation = if player { 0.7 } else { 1.35 };
    eprintln!(
        "encounter {mode:?} {rtt}/{loss} player={player} closest={closest:?} blocked={blocked:?} end={end} peak={peak} correction={correction}"
    );
    assert!((closest[0] - separation).abs() < 0.08);
    assert!((closest[1] - separation).abs() < 0.08);
    assert!(peak < 0.16);
    assert!(drawn(&host, &id).distance(drawn(&guest, &id)) < u * 0.001);
    if player {
        assert!(drawn(&host, &other).x < 3. * u && end > 0.5);
    } else {
        assert!(blocked.iter().all(|&x| (end - x - 1.).abs() < 0.06));
    }
}

#[test]
#[ignore = "real-time collision matrix"]
fn collision_stress_matrix() {
    for group in Impairment::matrix().collect::<Vec<_>>().chunks(3) {
        std::thread::scope(|scope| {
            for &(rtt, loss) in group {
                for mode in [Mode::TwoD, Mode::ThreeD] {
                    for player in [false, true] {
                        scope.spawn(move || encounter(mode, rtt, loss, player));
                    }
                }
            }
        });
    }
}
