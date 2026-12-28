//! Same-process timing. Each observation uses the same monotonic clock.

use super::*;
use std::collections::{BTreeMap, BTreeSet};

const PRESSES: usize = 200;
const STRIDE: usize = 18;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Route {
    Direct,
    DirectBoundary,
    Solo,
    Lan(u64),
}

#[derive(Resource, Default)]
struct Fresh(Keys);

#[derive(Resource)]
struct DirectTimes {
    tick: u64,
    at: Instant,
    settled: Instant,
}

struct Pulse {
    input: u64,
    edge: Instant,
    changed: Instant,
    frames: usize,
}

struct Applied {
    input: u64,
    tick: u64,
    at: Instant,
    settled: Instant,
    x: f32,
}

fn percentiles(mut values: Vec<f64>) -> (f64, f64) {
    values.sort_by(f64::total_cmp);
    let at = |p: usize| values[(values.len() * p).div_ceil(100) - 1];
    (at(50), at(95))
}

fn ms(a: Instant, b: Instant) -> f64 {
    b.duration_since(a).as_secs_f64() * 1000.
}

fn measure(route: Route) {
    let mode = Mode::TwoD;
    let lan = matches!(route, Route::Lan(_));
    let direct = matches!(route, Route::Direct | Route::DirectBoundary);
    let (project, id) = course(mode, u8::from(lan));
    let mut pair = None;
    let mut client = if let Route::Lan(rtt) = route {
        let (authority, host, guest, pace) = paired(project, rtt, 0.);
        pair = Some((authority, host, pace));
        guest
    } else {
        let mut app = world(project.clone());
        if route == Route::Solo {
            crate::server::follow(
                &mut app,
                crate::server::IntegratedServer::start(project, mode),
            );
        }
        app
    };
    client.add_systems(Update, crate::world::interpolate_poses);
    if lan {
        // The player publishes new controls in Update, after sampling the fixed tick.
        client.init_resource::<Fresh>().add_systems(
            Update,
            (|fresh: Res<Fresh>, _main: NonSend<Engine>| fresh.0.publish())
                .before(crate::predict::preview_guest),
        );
    }
    if direct {
        use crate::simulation::SimStep;
        client
            .insert_resource(DirectTimes {
                tick: 0,
                at: Instant::now(),
                settled: Instant::now(),
            })
            .add_systems(
                FixedUpdate,
                (|mut times: ResMut<DirectTimes>| {
                    times.at = Instant::now();
                    times.tick += 1;
                })
                .after(SimStep::Lifetimes)
                .before(SimStep::Common),
            )
            .add_systems(
                FixedPostUpdate,
                (|mut times: ResMut<DirectTimes>| {
                    times.settled = Instant::now();
                })
                .after(crate::dim2::record_poses)
                .after(crate::dim3::record_poses),
            );
    } else {
        client.world_mut().resource_mut::<Following>().trace = Some(vec![]);
    }
    let mut pulses = vec![];
    let mut applied = vec![];
    let mut decoded = vec![];
    let mut flights = BTreeMap::new();
    let mut poses = BTreeSet::new();
    let mut blocked = None;
    let mut waits = vec![];
    let mut rtts = vec![];
    let mut peak = 0f32;
    let mut next = Instant::now();
    let mut press = None;
    let mut start = next;
    let mut duration = 0.;
    let mut last_draw = 0.;
    let mut solo_x = None;
    let mut previous = Keys::default();
    let mut redraws = 0;
    let warm = 60;
    for frame in 0..warm + PRESSES * STRIDE + 60 {
        let i = frame.saturating_sub(warm);
        let sampling = (warm..warm + PRESSES * STRIDE).contains(&frame);
        if let Some((_, _, pace)) = &mut pair {
            pace();
        } else if route == Route::Solo {
            next += Duration::from_secs_f64(1. / 60.);
            if i % STRIDE == STRIDE - 1 {
                next += Duration::from_millis(1);
            }
            std::thread::sleep(next.saturating_duration_since(Instant::now()));
        }
        let edge = Instant::now();
        if frame == warm {
            start = edge;
        }
        if frame == warm + PRESSES * STRIDE {
            duration = ms(start, edge) / 1000.;
        }
        let x = if sampling && i % STRIDE < 6 {
            if (i / STRIDE).is_multiple_of(2) {
                1.
            } else {
                -1.
            }
        } else {
            0.
        };
        if sampling && i % STRIDE == 0 {
            assert!(press.is_none());
            press = Some((edge, frame, last_draw));
        }
        let keys = Keys {
            x,
            ..Default::default()
        };
        // Exercise interpolation both midway through a tick and exactly on its boundary.
        if route == Route::Direct && (frame == 1 || frame == 2) {
            let dt = client.world().resource::<Time<Fixed>>().timestep();
            client.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                if frame == 1 { dt + dt / 2 } else { dt },
            ));
        }
        if lan {
            // The host shares this thread's sensors, so restore the guest's last frame.
            client.world_mut().resource_mut::<Fresh>().0 = keys;
            previous.play(&mut client);
            previous = keys;
        } else {
            keys.play(&mut client);
        }
        let changed = Instant::now();
        let drawn_x = drawn(&client, &id).x;
        let input = if lan {
            prediction(&client).latest_tick() + 1
        } else {
            frame as u64 + 1
        };
        if let Some((when, first, prior)) = press
            && (drawn_x - prior).abs() > 0.001
        {
            assert!(
                (drawn_x - prior) * x > 0.,
                "{route:?} motion in the wrong direction at {i}: {prior} to {drawn_x}, input {x}"
            );
            pulses.push(Pulse {
                input: input - (frame - first) as u64,
                edge: when,
                changed,
                frames: frame - first + 1,
            });
            press = None;
        }
        if sampling && last_draw != drawn_x {
            redraws += 1;
        }
        last_draw = drawn_x;
        if direct {
            let times = client.world().resource::<DirectTimes>();
            applied.push(Applied {
                input,
                tick: times.tick,
                at: times.at,
                settled: times.settled,
                x: pose(&client, &id).position.x,
            });
            continue;
        }
        let mut following = client.world_mut().resource_mut::<Following>();
        if sampling {
            peak = peak.max(following.prediction.correction.unwrap_or_default());
            let link = following.server.lock().unwrap();
            poses.extend(link.pose_ticks(&id));
        }
        for (now, tick) in following.trace.as_mut().unwrap().drain(..) {
            if let Some(pose) = tick.poses.iter().find(|p| p.id == id) {
                solo_x = Some(pose.transform.translation.x);
            } else if !tick.partial {
                solo_x = None;
            }
            let Some(seat) = tick.seat.filter(|s| s.actor == id) else {
                continue;
            };
            if let Some((at, settled)) = tick.authority_times {
                applied.push(Applied {
                    input: seat.input_tick,
                    tick: tick.tick,
                    at,
                    settled,
                    x: solo_x.expect("missing the integrated player's initial pose"),
                });
            }
            if sampling {
                poses.insert(tick.tick);
            }
            decoded.push((seat.input_tick, tick.tick, tick.sequence, now));
        }
        if let Some((authority, host, _)) = &mut pair {
            authority.scope(|| Keys::default().play(host));
            let session = &host.world().non_send::<Engine>().lan;
            let host_link = link(host);
            let peer = host_link.seats()[0].0;
            let tick = session.tick;
            let settled = session.captured_at.unwrap();
            applied.push(Applied {
                input: host_link.input_tick(1),
                tick,
                at: session.applied_at.unwrap(),
                settled,
                x: drawn(host, &id).x,
            });
            if let Some((seq, base, sent)) = host_link.snapshot_flight(peer) {
                if flights.insert(seq, (base, sent)).is_none()
                    && let Some(since) = blocked.take()
                    && sampling
                {
                    waits.push(ms(since, Instant::now()));
                }
                if sent < tick {
                    blocked.get_or_insert(settled);
                }
            }
            if sampling {
                rtts.push(host_link.peer_stats(peer).unwrap().rtt_ms);
            }
        }
    }
    assert_eq!(pulses.len(), PRESSES);
    let mut apply = vec![];
    let mut settle = vec![];
    let mut ack = vec![];
    for (n, p) in pulses.iter().enumerate() {
        let idx = applied.partition_point(|a| a.input < p.input);
        let a = &applied[idx];
        assert!(a.input < p.input + 6, "{route:?} missed pulse {n}");
        let first = applied[idx..]
            .iter()
            .find(|b| b.x != applied[idx - 1].x)
            .unwrap();
        assert!(first.input < p.input + 6);
        apply.push(ms(p.edge, a.at));
        settle.push(ms(p.edge, first.settled));
        let trace = n == 0 || std::env::var_os("BLOCKLOOM_TRACE_PULSES").is_some();
        if direct {
            assert_eq!(
                first.input, p.input,
                "direct motion must start on the input tick"
            );
            if trace {
                eprintln!(
                    "{route:?} input={} applied={} moved={} apply={:.2} pose={:.2} transform={:.2} ms",
                    p.input,
                    a.tick,
                    first.tick,
                    apply[n],
                    settle[n],
                    ms(p.edge, p.changed)
                );
            }
            continue;
        }
        let &(_, tick, sequence, now) = decoded
            .iter()
            .find(|(input, t, _, _)| *input >= p.input && *t >= first.tick)
            .expect("no input acknowledgement");
        let base = if lan {
            let (base, sent) = flights[&sequence];
            assert_eq!(sent, tick);
            assert!(base < sequence);
            base
        } else {
            0
        };
        ack.push(ms(p.edge, now));
        if trace {
            eprintln!(
                "{route:?} input={} applied={} moved={} snapshot={sequence}/{base}@{tick} apply={:.2} pose={:.2} decode/ack={:.2} transform={:.2} ms",
                p.input,
                a.tick,
                first.tick,
                apply[n],
                settle[n],
                ack[n],
                ms(p.edge, p.changed)
            );
        }
    }
    let visible = percentiles(pulses.iter().map(|p| p.frames as f64).collect());
    let timing = percentiles(pulses.iter().map(|p| ms(p.edge, p.changed)).collect());
    let rate = |n: usize| n as f64 / duration;
    eprintln!(
        "{route:?} p50/p95 frames={visible:?} transform_ms={timing:.2?} apply_ms={:.2?} authority_pose_ms={:.2?} receive_ms={:.2?} changed_frames={redraws}",
        percentiles(apply),
        percentiles(settle),
        (!ack.is_empty()).then(|| percentiles(ack))
    );
    if lan {
        let rtt = percentiles(rtts);
        eprintln!(
            "{route:?} RTT_ms={rtt:.2?} correction={peak:.4}px distinct_poses/s={:.1} blocked_ms={:.2?}",
            rate(poses.len()),
            percentiles(waits)
        );
        if route == Route::Lan(50) {
            assert!(
                (85.0..=120.).contains(&rtt.0),
                "check measured round trip: {rtt:?}"
            );
        }
        if route == Route::Lan(100) {
            assert!(rtt.0 >= 95.);
        }
        assert!(peak <= 0.1);
    }
    if route == Route::DirectBoundary {
        // At zero overstep interpolation draws the preceding fixed pose exactly.
        assert!(pulses.iter().all(|p| p.frames == 2));
    } else {
        assert_eq!(visible, (1., 1.));
    }
}

#[test]
#[ignore = "real-time 200 presses per route"]
fn first_motion_phases() {
    std::thread::scope(|s| {
        for route in [
            Route::Direct,
            Route::DirectBoundary,
            Route::Solo,
            Route::Lan(0),
            Route::Lan(50),
            Route::Lan(100),
        ] {
            s.spawn(move || measure(route));
        }
    });
}
