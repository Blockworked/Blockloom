//! Research study 026's decisive test: a bell in room A, a listener in room B,
//! a doorway at the corner of the shared wall, the door shut, half open and
//! open. Four producers against a 5 cm grid shortest-path reference.
//! `cargo test -p blockloom-core --test audibility_corner -- --nocapture`
//! prints the table; add `--ignored ray_budget_sweep` for errors by budget.

use blockloom_core::audibility::{
    Audibility, Caster, Contact, Crossing, RAY_BUDGET, bend_effect, hear, hear_within,
};
use blockloom_core::sound::distance_gain;
use blockloom_core::soundscape::Occlusion;
use glam::Vec3;
use std::collections::BinaryHeap;
use std::time::Instant;

/// Axis-aligned walls in the x/z plane, infinitely tall. Counts casts.
struct Plan {
    walls: Vec<([f32; 2], [f32; 2])>,
    casts: u32,
}

impl Caster for Plan {
    fn cast(&mut self, from: Vec3, to: Vec3) -> Crossing {
        self.casts += 1;
        let mut hits: Vec<Contact> = self
            .walls
            .iter()
            .filter_map(|(min, max)| enter(from, to, *min, *max))
            .collect();
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        Crossing {
            walls: hits.len() as u32,
            first: hits.first().copied(),
        }
    }
}

fn enter(from: Vec3, to: Vec3, min: [f32; 2], max: [f32; 2]) -> Option<Contact> {
    let o = [from.x, from.z];
    let d = [to.x - from.x, to.z - from.z];
    let (mut t0, mut t1, mut axis, mut sign) = (0.0f32, 1.0f32, 0, 0.0);
    for i in 0..2 {
        if d[i].abs() < 1e-9 {
            if o[i] < min[i] || o[i] > max[i] {
                return None;
            }
            continue;
        }
        let (mut a, mut b) = ((min[i] - o[i]) / d[i], (max[i] - o[i]) / d[i]);
        if a > b {
            std::mem::swap(&mut a, &mut b);
        }
        if a > t0 {
            t0 = a;
            axis = i;
            sign = -d[i].signum();
        }
        t1 = t1.min(b);
        if t0 > t1 {
            return None;
        }
    }
    if t0 <= 0.0 || t0 >= 1.0 {
        return None;
    }
    let normal = if axis == 0 {
        Vec3::new(sign, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, sign)
    };
    Some(Contact {
        point: from + (to - from) * t0,
        normal,
        distance: (to - from).length() * t0,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Door {
    Shut,
    Half,
    Open,
}

impl Door {
    /// The part of the doorway (z 3..4) the door still covers.
    fn covers(self) -> Option<(f32, f32)> {
        match self {
            Door::Shut => Some((3.0, 4.0)),
            Door::Half => Some((3.0, 3.5)),
            Door::Open => None,
        }
    }
    fn gap(self) -> Option<(f32, f32)> {
        match self {
            Door::Shut => None,
            Door::Half => Some((3.5, 4.0)),
            Door::Open => Some((3.0, 4.0)),
        }
    }
}

/// Room A [0,4]x[0,4], room B [4,8]x[0,4], 10 cm walls.
fn plan(door: Door) -> Plan {
    let mut walls = vec![
        ([-0.1, -0.1], [8.1, 0.0]),
        ([-0.1, 4.0], [8.1, 4.1]),
        ([-0.1, 0.0], [0.0, 4.0]),
        ([8.0, 0.0], [8.1, 4.0]),
        ([3.95, 0.0], [4.05, 3.0]),
    ];
    if let Some((a, b)) = door.covers() {
        walls.push(([3.95, a], [4.05, b]));
    }
    Plan { walls, casts: 0 }
}

fn on() -> Occlusion {
    Occlusion {
        enabled: true,
        ..Occlusion::default()
    }
}

fn p(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, 0.0, z)
}

/// A shared answer shape for every producer.
#[derive(Clone, Copy, Debug)]
struct Heard {
    gain: f32,
    direction: Vec3,
}

impl From<Audibility> for Heard {
    fn from(a: Audibility) -> Self {
        Heard {
            gain: a.gain,
            direction: Vec3::from_array(a.direction),
        }
    }
}

/// Walls on the line and a free route (its corners), combined the way
/// `hear` combines them, so the reference only differs in route finding.
fn combine(source: Vec3, ear: Vec3, walls: u32, route: Option<&[Vec3]>) -> Heard {
    let occ = on();
    let d = source.distance(ear);
    let through = distance_gain(d, true) * occ.effect(walls, false).gain;
    let straight = (source - ear).normalize();
    let Some(route) = route else {
        return Heard {
            gain: through,
            direction: straight,
        };
    };
    let mut points = vec![ear];
    points.extend_from_slice(route);
    points.push(source);
    let length: f32 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    let turn: f32 = points
        .windows(3)
        .map(|w| (w[1] - w[0]).angle_between(w[2] - w[1]).to_degrees())
        .sum();
    let bent = distance_gain(length, true) * bend_effect(turn, &occ).0;
    let gain = (bent * bent + through * through).sqrt().min(1.0);
    let direction = if bent >= through {
        (points[1] - ear).normalize()
    } else {
        straight
    };
    Heard { gain, direction }
}

/// 5 cm occupancy grid, 8-connected Dijkstra, then string-pulled.
fn reference(door: Door, source: Vec3, ear: Vec3) -> Heard {
    let mut world = plan(door);
    let walls = world.cast(ear, source).walls;
    if walls == 0 {
        return combine(source, ear, 0, Some(&[]));
    }
    const CELL: f32 = 0.05;
    let (x0, z0) = (-0.1f32, -0.1f32);
    let (w, h) = (164usize, 84usize);
    let centre = |i: usize, j: usize| p(x0 + (i as f32 + 0.5) * CELL, z0 + (j as f32 + 0.5) * CELL);
    let blocked: Vec<bool> = (0..w * h)
        .map(|k| {
            let c = centre(k % w, k / w);
            world.walls.iter().any(|(min, max)| {
                c.x >= min[0] - 0.01
                    && c.x <= max[0] + 0.01
                    && c.z >= min[1] - 0.01
                    && c.z <= max[1] + 0.01
            })
        })
        .collect();
    let cell = |v: Vec3| (((v.x - x0) / CELL) as usize, ((v.z - z0) / CELL) as usize);
    let (si, sj) = cell(ear);
    let (ti, tj) = cell(source);
    let mut dist = vec![f32::INFINITY; w * h];
    let mut prev = vec![usize::MAX; w * h];
    let mut heap = BinaryHeap::new();
    dist[sj * w + si] = 0.0;
    heap.push((std::cmp::Reverse(0u64), sj * w + si));
    while let Some((std::cmp::Reverse(dk), k)) = heap.pop() {
        let dk = dk as f32 / 1e6;
        if dk > dist[k] {
            continue;
        }
        if k == tj * w + ti {
            break;
        }
        let (i, j) = ((k % w) as i64, (k / w) as i64);
        for (di, dj) in [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ] {
            let (ni, nj) = (i + di, j + dj);
            if ni < 0 || nj < 0 || ni >= w as i64 || nj >= h as i64 {
                continue;
            }
            let n = nj as usize * w + ni as usize;
            if blocked[n] {
                continue;
            }
            let step = if di != 0 && dj != 0 {
                std::f32::consts::SQRT_2
            } else {
                1.0
            } * CELL;
            if dk + step < dist[n] {
                dist[n] = dk + step;
                prev[n] = k;
                heap.push((std::cmp::Reverse(((dk + step) * 1e6) as u64), n));
            }
        }
    }
    let end = tj * w + ti;
    if !dist[end].is_finite() {
        return combine(source, ear, walls, None);
    }
    let mut cells = vec![source];
    let mut k = prev[end];
    while k != usize::MAX && k != sj * w + si {
        cells.push(centre(k % w, k / w));
        k = prev[k];
    }
    cells.push(ear);
    cells.reverse();
    // String pulling: from each corner, the farthest path point in sight.
    let mut corners = Vec::new();
    let mut at = 0;
    while at < cells.len() - 1 {
        let mut next = at + 1;
        for k in (at + 1..cells.len()).rev() {
            if world.cast(cells[at], cells[k]).walls == 0 {
                next = k;
                break;
            }
        }
        if next < cells.len() - 1 {
            corners.push(cells[next]);
        }
        at = next;
    }
    combine(source, ear, walls, Some(&corners))
}

/// Today's native rule: direction always the straight line; a clear detour
/// round the midpoint keeps full gain.
fn native_today(door: Door, source: Vec3, ear: Vec3) -> Heard {
    let occ = on();
    let mut world = plan(door);
    let d = source.distance(ear);
    let walls = world.cast(ear, source).walls;
    let mut bends = false;
    if walls > 0 {
        let span = source - ear;
        let dir = span / d;
        let mid = (source + ear) * 0.5;
        let step = (d * 0.25).max(1.0);
        let side = dir.cross(Vec3::Y).normalize_or_zero();
        'search: for scale in [1.0, 2.0] {
            for s in [side, -side, Vec3::Y] {
                let via = mid + s * step * scale;
                if world.cast(ear, via).walls == 0 && world.cast(via, source).walls == 0 {
                    bends = true;
                    break 'search;
                }
            }
        }
    }
    Heard {
        gain: distance_gain(d, true) * occ.effect(walls, bends).gain,
        direction: (source - ear).normalize(),
    }
}

fn analytic(source: Vec3, ear: Vec3) -> Heard {
    Heard {
        gain: distance_gain(source.distance(ear), true),
        direction: (source - ear).normalize(),
    }
}

/// Room graph: one portal edge, the doorway gap, crossed at the point
/// nearest the straight line.
fn room_graph(door: Door, source: Vec3, ear: Vec3) -> Heard {
    let route = door.gap().map(|(a, b)| {
        let t = (4.0 - ear.x) / (source.x - ear.x);
        let z = (ear.z + (source.z - ear.z) * t).clamp(a, b);
        vec![p(4.0, z)]
    });
    let walls = if route
        .as_ref()
        .is_some_and(|r| (r[0] - ear).normalize().dot((source - ear).normalize()) > 0.99999)
    {
        0
    } else {
        1
    };
    combine(source, ear, walls, route.as_deref())
}

fn db(a: f32, b: f32) -> f32 {
    (20.0 * (a.max(1e-6) / b.max(1e-6)).log10()).abs()
}

fn degrees(a: Vec3, b: Vec3) -> f32 {
    a.angle_between(b).to_degrees()
}

/// 64 source/listener pairs, one in each room, from a fixed seed.
fn poses() -> Vec<(Vec3, Vec3)> {
    let mut seed = 0x2026_u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((seed >> 33) as f32) / (u32::MAX >> 1) as f32
    };
    (0..64)
        .map(|_| {
            let source = p(0.3 + 3.4 * next(), 0.3 + 3.4 * next());
            let ear = p(4.3 + 3.4 * next(), 0.3 + 3.4 * next());
            (source, ear)
        })
        .collect()
}

/// A producer's answer for (source, listener), with the rays it cast.
type Producer<'a> = dyn Fn(Vec3, Vec3) -> (Heard, u32) + 'a;

#[test]
fn the_shared_query_passes_the_corner_test() {
    let occ = on();
    // Canonical clear-corner case.
    let (bell, ear) = (p(1.0, 1.0), p(7.0, 1.0));
    let shut = hear(&mut plan(Door::Shut), bell, ear, true, &occ);
    let open = hear(&mut plan(Door::Open), bell, ear, true, &occ);
    let rise = 20.0 * (open.gain / shut.gain).log10();
    let turn = degrees(
        Vec3::from_array(open.direction),
        Vec3::from_array(shut.direction),
    );
    println!(
        "canonical: shut {:?} {:.3}, open {:?} {:.3}, +{rise:.1} dB, {turn:.1} deg",
        shut.route, shut.gain, open.route, open.gain
    );
    assert!(
        rise >= 3.0,
        "opening the door changed loudness by {rise:.1} dB"
    );
    assert!(
        turn >= 15.0,
        "opening the door turned the bell {turn:.1} degrees"
    );
    let today = (
        native_today(Door::Shut, bell, ear),
        native_today(Door::Open, bell, ear),
    );
    println!(
        "canonical today: +{:.1} dB, {:.1} deg",
        20.0 * (today.1.gain / today.0.gain).log10(),
        degrees(today.0.direction, today.1.direction)
    );

    let poses = poses();
    println!("door  producer        >3dB  >25deg  mean dB  mean deg  max rays");
    let mut timings = Vec::new();
    let mut fails = Vec::new();
    for door in [Door::Shut, Door::Half, Door::Open] {
        let truth: Vec<Heard> = poses.iter().map(|&(s, e)| reference(door, s, e)).collect();
        let producers: [(&str, &Producer<'_>); 4] = [
            ("analytic", &|s, e| (analytic(s, e), 0)),
            ("native today", &|s, e| (native_today(door, s, e), 0)),
            ("shared query", &|s, e| {
                let a = hear(&mut plan(door), s, e, true, &occ);
                // The player and an NPC at the same pose agree.
                assert_eq!(a, hear(&mut plan(door), s, e, true, &occ));
                (a.into(), a.rays)
            }),
            ("room graph", &|s, e| (room_graph(door, s, e), 0)),
        ];
        for (name, produce) in producers {
            let (mut loud, mut wrong, mut sum_db, mut sum_deg, mut max_rays) = (0, 0, 0.0, 0.0, 0);
            for (k, &(s, e)) in poses.iter().enumerate() {
                let (heard, rays) = produce(s, e);
                let (e_db, e_deg) = (
                    db(heard.gain, truth[k].gain),
                    degrees(heard.direction, truth[k].direction),
                );
                loud += (e_db > 3.0) as u32;
                wrong += (e_deg > 25.0) as u32;
                sum_db += e_db;
                sum_deg += e_deg;
                max_rays = max_rays.max(rays);
            }
            println!(
                "{:<5} {:<14} {:>5} {:>7} {:>8.2} {:>9.1} {:>9}",
                format!("{door:?}"),
                name,
                loud,
                wrong,
                sum_db / 64.0,
                sum_deg / 64.0,
                max_rays
            );
            if name == "shared query" {
                assert!(max_rays <= RAY_BUDGET);
                let bad = poses
                    .iter()
                    .enumerate()
                    .filter(|&(k, &(s, e))| {
                        let h = produce(s, e).0;
                        db(h.gain, truth[k].gain) > 3.0
                            || degrees(h.direction, truth[k].direction) > 25.0
                    })
                    .count();
                if bad * 10 > poses.len() {
                    fails.push(format!("{door:?}: {bad} of 64 poses off"));
                }
            }
        }
        for &(s, e) in &poses {
            let start = Instant::now();
            std::hint::black_box(hear(&mut plan(door), s, e, true, &occ));
            timings.push(start.elapsed().as_secs_f64() * 1e3);
        }
    }
    timings.sort_by(f64::total_cmp);
    let p95 = timings[timings.len() * 95 / 100];
    println!("query time p95 {p95:.4} ms (box caster, not Rapier)");
    assert!(fails.is_empty(), "{fails:?}");
}

/// Prints how many poses each ray budget gets wrong.
#[test]
#[ignore]
fn ray_budget_sweep() {
    let occ = on();
    let poses = poses();
    for door in [Door::Half, Door::Open] {
        let truth: Vec<Heard> = poses.iter().map(|&(s, e)| reference(door, s, e)).collect();
        for budget in [4, 6, 8, 10, 12, 16, 24] {
            let (mut off, mut max_rays, mut sum_rays) = (0, 0, 0);
            for (k, &(s, e)) in poses.iter().enumerate() {
                let a = hear_within(&mut plan(door), s, e, true, &occ, budget);
                let h = Heard::from(a);
                off += (db(h.gain, truth[k].gain) > 3.0
                    || degrees(h.direction, truth[k].direction) > 25.0)
                    as u32;
                max_rays = max_rays.max(a.rays);
                sum_rays += a.rays;
            }
            println!(
                "{door:?} budget {budget:>2}: {off:>2} of 64 off, mean rays {:.1}, max {max_rays}",
                sum_rays as f32 / 64.0
            );
        }
    }
}
