//! Cave networks: a jittered graph of chambers joined by tunnels and ramps on three levels.
use super::{HOME, Keep, Landmarks, blend, field, hash, ramp, unit};

// Nearly every test misses. Keep the original distance calculation inside the box.
#[inline]
fn radius_ratio(dx: f32, dz: f32, r: f32) -> f32 {
    if dx.abs() >= r || dz.abs() >= r {
        1.
    } else {
        dx.hypot(dz) / r
    }
}

const WATER: i32 = 40;
const CELL: f32 = 64.;
// Eight mouth headings, so no trig per column.
const DIRS: [(f32, f32); 8] = [
    (1., 0.),
    (0.707, 0.707),
    (0., 1.),
    (-0.707, 0.707),
    (-1., 0.),
    (-0.707, -0.707),
    (0., -1.),
    (0.707, -0.707),
];

#[derive(Clone, Copy, Default)]
struct Node {
    x: f32,
    z: f32,
    y: f32,
    links: u32,
    room: f32,
    tall: f32,
}

// One node per 64-block cell, kept 12 blocks inside it so a 3x3 window sees every nearby part.
#[inline]
fn node(s: u32, i: i32, j: i32) -> Node {
    let h = hash(s, i, 7, j);
    let k = hash(s ^ 0x9E37, i, 11, j);
    // Regions of 3x3 cells mostly share a level, so ramps gather on their borders.
    let region = hash(s ^ 0x51ED, i.div_euclid(3), 5, j.div_euclid(3));
    let level = if k & 7 < 2 { k >> 3 } else { region } % 3;
    let jit = unit(k);
    let y = match level {
        0 => 12. + 8. * jit,
        1 => 27. + 8. * jit,
        _ => 50. + 12. * jit,
    };
    let room = if h & 3 == 0 {
        0.
    } else {
        5. + 7. * unit(k.rotate_left(9))
    };
    Node {
        x: i as f32 * CELL + 12. + unit(h) * 40.,
        z: j as f32 * CELL + 12. + unit(h.rotate_left(12)) * 40.,
        y,
        links: hash(s ^ 0x7A11, i, 13, j),
        room,
        tall: 4. + room * (0.45 + 0.35 * unit(h.rotate_left(20))),
    }
}

// Air bits lo..=hi.
#[inline]
fn span(lo: i32, hi: i32) -> u128 {
    let (lo, hi) = (lo.max(0), hi.min(127));
    if hi < lo {
        0
    } else {
        (u128::MAX >> (127 - hi)) & (u128::MAX << lo)
    }
}

// Adjacent columns use the same nine nodes. Rebuild only when the warped cell changes.
type Neighborhood = Option<(u32, i32, i32, [Node; 9])>;
thread_local! { static LOCAL:std::cell::RefCell<Neighborhood>=const{std::cell::RefCell::new(None)}; }

/// Air bits `1 << y` to drill out of a solid column whose surface is `ground`.
pub(super) fn carve(marks: &Landmarks, seed: u32, x: i32, z: i32, ground: i32) -> u128 {
    // Low land and lake beds stay sealed.
    if ground < WATER + 6 {
        return 0;
    }
    let (rx, rz) = (x - HOME, z - HOME);
    let (fx, fz) = (rx as f32, rz as f32);
    if marks.clears(Keep::Caves, fx, fz, 0.) {
        return 0;
    }
    let s = seed ^ 0xCA7E_0B1D;
    let wx = fx + 9. * field(s ^ 1, fx, fz, 37.);
    let wz = fz + 9. * field(s ^ 2, fx, fz, 41.);
    let wob = field(s ^ 3, fx, fz, 13.);
    let ci = (wx / CELL).floor() as i32;
    let cj = (wz / CELL).floor() as i32;
    let nodes = LOCAL.with_borrow_mut(|cache| {
        if let Some((key, i, j, nodes)) = cache
            && (*key, *i, *j) == (s, ci, cj)
        {
            return *nodes;
        }
        let nodes = std::array::from_fn(|n| node(s, ci - 1 + n as i32 % 3, cj - 1 + n as i32 / 3));
        *cache = Some((s, ci, cj, nodes));
        nodes
    });
    let g = ground as f32;
    let sealed = span(3, ground - 4);
    let opened = span(3, ground);
    // Cells at or below the water line need a thick roof so nothing leaks into lakes.
    let wet = span(0, WATER + 1) & !span(0, ground - 10);
    let mut mask = 0u128;
    // Cap a passage under the surface by sinking it, so shallow ground keeps it continuous.
    let mut push = |floor: f32, roof: f32, open: bool| {
        let (floor, roof) = if open {
            (floor, roof)
        } else {
            let sink = (roof - (g - 4.)).max(0.);
            (floor - sink, roof - sink)
        };
        let bits = span(floor.round() as i32, roof as i32 - 1);
        mask |= bits & if open { opened } else { sealed };
    };

    let w = 2.3 + 0.9 * wob;
    let tunnel = 4.3 + 0.8 * wob;
    for n in 0..9 {
        let a = nodes[n];
        // Chamber: flat floor with a rounded rim and a domed roof.
        if a.room > 0. {
            let r = a.room * (1. + 0.18 * wob);
            let q = radius_ratio(wx - a.x, wz - a.z, r);
            if q < 1. {
                let q2 = q * q;
                push(a.y + 3. * q2 * q2, a.y + a.tall * (1. - q2).sqrt(), false);
            }
        }
        // Tunnels to the right, below and on one diagonal, where the slope stays walkable.
        let (di, dj) = (n % 3, n / 3);
        for (link, ok) in [(1, di < 2), (3, dj < 2), (4, di < 2 && dj < 2)] {
            let pick = a.links >> (link * 3) & 15;
            if !ok || pick < if link == 4 { 12 } else { 5 } {
                continue;
            }
            let b = nodes[n + link];
            let (ex, ez) = (b.x - a.x, b.z - a.z);
            let len2 = ex * ex + ez * ez;
            if (b.y - a.y).abs() > 0.6 * len2.sqrt() {
                continue;
            }
            let t = (((wx - a.x) * ex + (wz - a.z) * ez) / len2).clamp(0., 1.);
            let q = radius_ratio(wx - a.x - ex * t, wz - a.z - ez * t, w);
            if q < 1. {
                let y = blend(a.y, b.y, t);
                push(y + 1.2 * q * q, y + tunnel * (1. - q * q).sqrt(), false);
            }
        }
        // Upper nodes may send a rising ramp out to the hillside.
        if a.y >= 50. && a.links >> 24 & 15 < 5 {
            let (dx, dz) = DIRS[(a.links >> 20 & 7) as usize];
            let along = ((wx - a.x) * dx + (wz - a.z) * dz).clamp(0., 44.);
            let q = radius_ratio(wx - a.x - dx * along, wz - a.z - dz * along, w * 0.85);
            if q < 1. {
                let y = a.y + 0.6 * along;
                // Open to the sky only once the ramp has left its chamber.
                let open = ramp(a.room, a.room + 6., along) > 0.5;
                push(y + 1.2 * q * q, y + tunnel * (1. - q * q).sqrt(), open);
            }
        }
    }
    mask & !wet
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAR: i32 = HOME + 3000;

    fn carve(seed: u32, x: i32, z: i32, ground: i32) -> u128 {
        super::carve(&Landmarks::default(), seed, x, z, ground)
    }

    #[test]
    fn cleared_boxes_and_low_ground_stay_solid() {
        let marks = Landmarks::parse(&["clear caves -178 -320 178 150".into()]).unwrap();
        for seed in [15679, 23598, 12345] {
            let mut open = 0;
            for rx in (-177..=177).step_by(7) {
                for rz in (-319..150).step_by(5) {
                    let (x, z) = (HOME + rx, HOME + rz);
                    assert_eq!(super::carve(&marks, seed, x, z, 90), 0);
                    open += u32::from(carve(seed, x, z, 90) != 0);
                }
            }
            assert!(open > 0, "caves without the box");
            for x in 0..200 {
                for z in 0..50 {
                    assert_eq!(carve(seed, FAR + x, FAR + z * 3, WATER + 5), 0);
                }
            }
        }
    }

    #[test]
    fn bedrock_roof_and_water_rules_hold() {
        for ground in [46, 52, 70, 100, 124] {
            for x in 0..300 {
                for z in 0..60 {
                    let m = carve(7, FAR + x, FAR + z * 5, ground);
                    assert_eq!(m & span(0, 2), 0);
                    assert_eq!(m & !span(0, ground), 0, "above ground {ground}");
                    assert_eq!(m & span(0, WATER + 1) & !span(0, ground - 10), 0);
                }
            }
        }
    }

    #[test]
    fn caves_are_common_but_not_hollow() {
        let mut hit = 0;
        for x in 0..400 {
            for z in 0..400 {
                hit += (carve(99, FAR + x, FAR + z, 90) != 0) as u32;
            }
        }
        let share = hit as f32 / 160_000.;
        assert!((0.04..0.35).contains(&share), "share {share}");
    }

    #[test]
    fn hillsides_get_entrances() {
        let mut open = 0;
        for x in 0..512 {
            for z in 0..512 {
                open += (carve(5, FAR + x, FAR + z, 72) >> 72 & 1) as u32;
            }
        }
        assert!(open > 20, "open {open}");
    }

    // Most air belongs to one network that walks between levels.
    #[test]
    fn network_is_connected() {
        const N: usize = 256;
        let cols: Vec<u128> = (0..N * N)
            .map(|i| carve(42, FAR + (i % N) as i32, FAR + (i / N) as i32, 110))
            .collect();
        let mut seen = vec![0u128; N * N];
        let (mut total, mut best, mut levels) = (0, 0, 0);
        for start in 0..N * N {
            let mut free = cols[start] & !seen[start];
            while free != 0 {
                let y = free.trailing_zeros();
                let mut stack = vec![(start, y)];
                seen[start] |= 1 << y;
                let (mut size, mut lo, mut hi) = (0, y, y);
                while let Some((c, y)) = stack.pop() {
                    size += 1;
                    (lo, hi) = (lo.min(y), hi.max(y));
                    let (cx, cz) = (c % N, c / N);
                    let mut next = |c: usize, y: u32| {
                        if cols[c] >> y & 1 == 1 && seen[c] >> y & 1 == 0 {
                            seen[c] |= 1 << y;
                            stack.push((c, y));
                        }
                    };
                    if y > 0 {
                        next(c, y - 1);
                    }
                    if y < 127 {
                        next(c, y + 1);
                    }
                    if cx > 0 {
                        next(c - 1, y);
                    }
                    if cx + 1 < N {
                        next(c + 1, y);
                    }
                    if cz > 0 {
                        next(c - N, y);
                    }
                    if cz + 1 < N {
                        next(c + N, y);
                    }
                }
                total += size;
                if size > best {
                    (best, levels) = (size, hi - lo);
                }
                free = cols[start] & !seen[start];
            }
        }
        assert!(best * 2 > total, "largest {best} of {total}");
        assert!(levels > 30, "spans {levels}");
    }
}
