//! The shape itself: how close it keeps to the true curve, what it refuses,
//! and whether what it draws and what it collides as are sound.

use blockloom_corridor::*;
use glam::DVec3;
use std::collections::HashMap;

struct Dice(u64);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.roll()
    }
}

fn along(places: &[[f32; 3]], preset: Preset) -> Source {
    let mut source = Source {
        path: Path::through(places.iter().copied()),
        profile: preset.profile(),
        ..Source::default()
    };
    if preset == Preset::Pipe {
        source.path.upright = Upright::Carried;
    }
    source
}

fn bake(source: &Source) -> Bake {
    compile(source, &Inputs::default()).unwrap_or_else(|t| panic!("{t}"))
}

fn refused(source: &Source) -> Trouble {
    compile(source, &Inputs::default()).expect_err("a refusal")
}

fn v(p: [f32; 3]) -> DVec3 {
    DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64)
}

/// Wandering paths no profile of ours is too wide for.
fn wandering(seed: u64) -> Source {
    let mut dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut at = [0.0f32; 3];
    let mut heading = 0.0f32;
    let mut places = vec![at];
    for _ in 0..5 {
        heading += dice.between(-0.9, 0.9);
        let step = dice.between(18.0, 40.0);
        at = [
            at[0] + heading.sin() * step,
            at[1] + dice.between(-4.0, 4.0),
            at[2] - heading.cos() * step,
        ];
        places.push(at);
    }
    let preset = Preset::ALL[(seed % 5) as usize];
    let mut source = along(&places, preset);
    for knot in &mut source.path.knots {
        knot.bank = dice.between(-12.0, 12.0);
        knot.width = dice.between(0.8, 1.4);
    }
    source
}

fn to_line(p: DVec3, line: &[DVec3]) -> f64 {
    line.windows(2)
        .map(|w| curve::to_segment(p, w[0], w[1]))
        .fold(f64::INFINITY, f64::min)
}

#[test]
fn every_edge_of_the_profile_keeps_within_the_promised_distance() {
    let mut worst = 0.0f64;
    for seed in 1..=40 {
        let source = wandering(seed);
        let rough = rings(&source);
        let mut close = source.clone();
        close.quality = Quality {
            deviation: 0.0005,
            turn: 0.5,
            step: 0.4,
        };
        let true_ = compile::rings(&close).unwrap();
        let points: Vec<([f32; 2], bool)> = source
            .profile
            .strips
            .iter()
            .flat_map(|s| s.points.iter().map(|p| (*p, s.fixed)))
            .chain([([0.0; 2], true)])
            .collect();
        for (point, fixed) in points {
            let edge = |rings: &[compile::Ring]| -> Vec<DVec3> {
                rings
                    .iter()
                    .map(|r| {
                        let x = point[0] as f64 * if fixed { 1.0 } else { r.width };
                        r.place + r.frame.right * x + r.frame.up * point[1] as f64
                    })
                    .collect()
            };
            let (coarse, fine) = (edge(&rough), edge(&true_));
            for p in fine.iter().step_by(3) {
                worst = worst.max(to_line(*p, &coarse));
            }
        }
    }
    println!("farthest off: {worst:.5} m of 0.01");
    // The fine one is itself off by up to half a millimetre.
    assert!(worst <= 0.0105, "{worst}");
    assert!(
        worst > 0.002,
        "the bound is so loose it says nothing: {worst}"
    );
}

fn rings(source: &Source) -> Vec<compile::Ring> {
    compile::rings(source).unwrap_or_else(|t| panic!("{t}"))
}

#[test]
fn a_metre_is_a_metre_however_the_curve_runs() {
    // Straight, but the curve's own clock runs wildly unevenly.
    let mut source = along(&[[0.0; 3], [10.0, 0.0, 0.0]], Preset::Path);
    source.quality.step = 100.0;
    let [a, b] = &mut source.path.knots[..] else {
        unreachable!()
    };
    (a.mode, a.ahead) = (KnotMode::Smooth, [0.01, 0.0, 0.0]);
    (b.mode, b.back) = (KnotMode::Smooth, [-9.98, 0.0, 0.0]);
    let bake = bake(&source);
    assert!((bake.stats.length - 10.0).abs() < 1e-6);
    for i in 0..=1000 {
        let s = f64::from(i) / 100.0;
        let pose = bake.track.at(s, Ends::Clamp).unwrap();
        assert!((pose.place.x - s).abs() < 1e-6, "{s}: {:?}", pose.place);
    }
    // The texture counts the same metres: one repeat every four.
    for page in &bake.pages {
        let batch = &page.batches[0];
        for (p, uv) in batch.positions.iter().zip(&batch.uvs) {
            // The ends are drawn flat on, not along.
            if batch.normals[0][0].abs() > 0.9 {
                continue;
            }
            let v = -p[0] / 4.0;
            let off = (v - uv[1]).rem_euclid(1.0);
            assert!(off.min(1.0 - off) < 1e-4 || p[0] == 0.0 || p[0] == 10.0);
        }
    }
}

#[test]
fn distances_run_on_across_every_ring() {
    for seed in 1..=20 {
        let bake = bake(&wandering(seed));
        let track = &bake.track;
        let long = track.length();
        assert!(track.pieces() > 10);
        let stops: Vec<f64> = track.rings().collect();
        for w in stops.windows(3) {
            for s in [w[1], w[1] - 1e-7, w[1] + 1e-7, (w[0] + w[1]) * 0.5] {
                let here = track.at(s, Ends::Usual).unwrap();
                assert_eq!(here.along, s);
                let next = track.at(s + 1e-6, Ends::Usual).unwrap();
                assert!((next.place - here.place).length() < 2e-6);
                assert!(next.forward.dot(here.forward) > 0.999_999);
                assert!(here.right.dot(here.up).abs() < 1e-9);
                let near = track.nearest(here.place);
                assert!(near.distance < 1e-9);
                assert!((near.along - s).abs() < 1e-6, "{} {s}", near.along);
            }
        }
        assert_eq!(track.at(-5.0, Ends::Usual).unwrap().along, 0.0);
        assert_eq!(track.at(long + 5.0, Ends::Usual).unwrap().along, long);
        assert!(track.at(-1e-9, Ends::Open).is_none());
        assert!(track.at(f64::NAN, Ends::Usual).is_none());
        // Both bounds hold for the length the bake says.
        let fine = {
            let mut s = wandering(seed);
            s.quality = Quality {
                deviation: 0.0005,
                turn: 0.5,
                step: 0.2,
            };
            rings(&s).last().unwrap().along
        };
        assert!(fine >= long - 1e-9 && fine <= long + bake.stats.short_by + 1e-9);
    }
}

#[test]
fn the_nearest_place_is_the_one_a_plain_search_finds() {
    let mut dice = Dice(77);
    for seed in 1..=12 {
        let track = bake(&wandering(seed)).track;
        let stops: Vec<f64> = track.rings().collect();
        let places: Vec<DVec3> = stops
            .iter()
            .map(|s| track.at(*s, Ends::Clamp).unwrap().place)
            .collect();
        for _ in 0..200 {
            let p = DVec3::new(
                dice.between(-120.0, 120.0) as f64,
                dice.between(-30.0, 30.0) as f64,
                dice.between(-160.0, 30.0) as f64,
            );
            let near = track.nearest(p);
            assert!((near.distance - to_line(p, &places)).abs() < 1e-9);
            let pose = track.at(near.along, Ends::Clamp).unwrap();
            assert!((pose.place - p).length() - near.distance < 1e-9);
            let half = track.length() * 0.5;
            let part = track.nearest_around(p, near.along, half);
            assert_eq!(part.along, near.along);
        }
    }
}

#[test]
fn a_knot_put_in_between_moves_nothing() {
    for seed in 1..=20 {
        let before = wandering(seed);
        let mut after = before.clone();
        let id = after.path.insert(2, 0.37).unwrap();
        assert_eq!(after.path.index(id), Some(3));
        let (a, b) = (bake(&before), bake(&after));
        // Not the same bytes: the rings may fall elsewhere. The same shape.
        assert!(
            (a.stats.length - b.stats.length).abs() <= a.stats.short_by + b.stats.short_by + 1e-3
        );
        for i in 0..=100 {
            let s = a.stats.length * f64::from(i) / 100.0;
            let p = a.track.at(s, Ends::Clamp).unwrap();
            let near = b.track.nearest(p.place);
            assert!(near.distance < 0.021, "{}", near.distance);
            let q = b.track.at(near.along, Ends::Clamp).unwrap();
            assert!((q.width - p.width).abs() < 0.02);
            assert!(q.up.dot(p.up) > 0.999, "{seed} {s}: {}", q.up.dot(p.up));
            assert!((near.along - s).abs() < 0.05);
        }
        // The other knots are the same ones.
        let ids: Vec<u32> = after
            .path
            .knots
            .iter()
            .map(|k| k.id)
            .filter(|k| *k != id)
            .collect();
        assert_eq!(
            ids,
            before.path.knots.iter().map(|k| k.id).collect::<Vec<_>>()
        );
    }
}

#[test]
fn what_cannot_be_swept_is_refused_with_the_place_to_look() {
    let flat = |places: &[[f32; 3]]| along(places, Preset::Road);
    let smooth = |source: &mut Source, i: usize, back: [f32; 3], ahead: [f32; 3]| {
        let knot = &mut source.path.knots[i];
        (knot.mode, knot.back, knot.ahead) = (KnotMode::Smooth, back, ahead);
    };
    let straight = [[0.0; 3], [0.0, 0.0, -20.0], [0.0, 0.0, -40.0]];

    assert_eq!(refused(&flat(&[[0.0; 3]])).kind, TroubleKind::Path);
    let same = refused(&flat(&[
        [0.0; 3],
        [0.0, 0.0, -20.0],
        [0.0, 0.0, -20.0],
        [0.0, 0.0, -40.0],
    ]));
    assert_eq!((same.kind, same.knot), (TroubleKind::Path, Some(3)));

    // A handle that isn't in line with the other, and one that is missing.
    let mut bent = flat(&straight);
    smooth(&mut bent, 1, [0.0, 0.0, 6.0], [6.0, 0.0, 0.0]);
    let corner = refused(&bent);
    assert_eq!((corner.kind, corner.knot), (TroubleKind::Corner, Some(2)));
    let mut stuck = flat(&straight);
    smooth(&mut stuck, 1, [0.0, 0.0, 6.0], [0.0; 3]);
    assert_eq!(refused(&stuck).kind, TroubleKind::Stops);

    // Forwards, back, and forwards again on one line.
    let mut back = flat(&straight);
    smooth(&mut back, 0, [0.0, 0.0, 30.0], [0.0, 0.0, -60.0]);
    smooth(&mut back, 1, [0.0, 0.0, 60.0], [0.0, 0.0, -6.0]);
    let back = refused(&back);
    assert_eq!(back.kind, TroubleKind::Stops);
    assert!(back.place.is_some());

    let mut up = flat(&[[0.0; 3], [0.0, 20.0, -0.5], [0.0, 40.0, -1.0]]);
    assert_eq!(refused(&up).kind, TroubleKind::Steep);
    up.path.upright = Upright::Carried;
    bake(&up);

    // A bend of 2 m under a road 3.5 m to each side.
    let hairpin = flat(&[
        [0.0; 3],
        [0.0, 0.0, -20.0],
        [2.0, 0.0, -22.0],
        [4.0, 0.0, -20.0],
        [4.0, 0.0, 0.0],
    ]);
    let tight = refused(&hairpin);
    assert_eq!(tight.kind, TroubleKind::Tight);
    assert!(tight.message.contains(": "), "{tight}");

    let mut wide = flat(&straight);
    wide.path.knots[1].at[0] = f32::NAN;
    assert_eq!(refused(&wide).kind, TroubleKind::Path);
}

#[test]
fn crossing_over_itself_is_fine_and_crossing_through_itself_is_not() {
    let eight = |height: f32| {
        along(
            &[
                [-40.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [30.0, height * 0.3, -15.0],
                [30.0, height * 0.6, -45.0],
                [0.0, height, -45.0],
                [0.0, height, -20.0],
                [0.0, height, 0.0],
                [0.0, height, 30.0],
            ],
            Preset::Road,
        )
    };
    let over = bake(&eight(6.0));
    let under = refused(&eight(0.2));
    assert_eq!(under.kind, TroubleKind::Crosses);
    assert!(under.message.contains("again at"));
    // Seen from above there are two decks where they cross.
    let print = Footprint::new(&over.track, FootprintRule::default(), |p| p);
    let both = print.at(0.0, 0.0);
    assert_eq!(both.len(), 2);
    assert!((both[0].height - 0.0).abs() < 0.3 && (both[1].height - 6.0).abs() < 0.3);
    assert!(both[1].along - both[0].along > 50.0);
}

/// The first corner within two millimetres of each: in a hollow, faces run on
/// past their corner instead of sharing it.
fn met(positions: &[[f32; 3]]) -> Vec<u32> {
    let mut cells: HashMap<[i32; 3], Vec<u32>> = HashMap::new();
    let mut out = Vec::new();
    for (i, p) in positions.iter().enumerate() {
        let cell = p.map(|v| (v / 0.01).floor() as i32);
        let near = (0..27).find_map(|k| {
            let [x, y, z] = [k % 3 - 1, k / 3 % 3 - 1, k / 9 - 1];
            let there = cells.get(&[cell[0] + x, cell[1] + y, cell[2] + z])?;
            let close = |j: &&u32| v(positions[**j as usize]).distance(v(*p)) < 0.002;
            there.iter().find(close).copied()
        });
        out.push(near.unwrap_or_else(|| {
            cells.entry(cell).or_default().push(i as u32);
            i as u32
        }));
    }
    out
}

/// Every edge of a closed-up shape is shared by two triangles that run along
/// it opposite ways, and it holds a positive volume.
fn closed_up(positions: &[[f32; 3]], indices: &[u32]) -> f64 {
    let same = met(positions);
    let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
    let mut volume = 0.0;
    for t in indices.as_chunks::<3>().0 {
        let t = t.map(|i| same[i as usize]);
        let [a, b, c] = t.map(|i| v(positions[i as usize]));
        volume += a.dot(b.cross(c)) / 6.0;
        for (p, q) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *edges.entry((p, q)).or_default() += 1;
        }
    }
    for ((p, q), n) in &edges {
        assert_eq!(*n, 1, "an edge is used twice the same way");
        assert_eq!(edges.get(&(*q, *p)), Some(&1), "an edge has no other side");
    }
    volume
}

#[test]
fn solids_are_closed_up_and_face_out() {
    for preset in [Preset::Path, Preset::Road, Preset::Rails, Preset::Pipe] {
        let straight = bake(&along(&[[0.0; 3], [0.0, 0.0, -30.0]], preset));
        let volume = closed_up(&straight.solid.positions, &straight.solid.indices);
        let area: f64 = preset
            .profile()
            .strips
            .iter()
            .filter(|s| s.solid)
            .map(|s| {
                let n = s.points.len();
                let twice: f64 = (0..n)
                    .map(|i| {
                        let (a, b) = (s.points[i], s.points[(i + 1) % n]);
                        (a[0] * b[1] - b[0] * a[1]) as f64
                    })
                    .sum();
                twice.abs() * if s.inside { -0.5 } else { 0.5 }
            })
            .sum();
        assert!(
            (volume - area * 30.0).abs() < area * 30.0 * 0.002,
            "{preset:?} {volume} {}",
            area * 30.0
        );
    }
    for seed in 1..=20 {
        let source = wandering(seed);
        if seed % 5 != 3 {
            let bake = bake(&source);
            assert!(closed_up(&bake.solid.positions, &bake.solid.indices) > 0.0);
        }
    }
}

#[test]
fn stretches_meet_without_a_seam() {
    for seed in 1..=20 {
        let bake = bake(&wandering(seed));
        assert!(bake.pages.len() > 1);
        for pair in bake.pages.windows(2) {
            assert_eq!(pair[0].to, pair[1].from);
            for batch in &pair[1].batches {
                let before = pair[0]
                    .batches
                    .iter()
                    .find(|b| b.surface == batch.surface)
                    .unwrap();
                let ends: HashMap<[u32; 6], [f32; 2]> = before
                    .positions
                    .iter()
                    .zip(&before.normals)
                    .zip(&before.uvs)
                    .map(|((p, n), uv)| {
                        ([p[0], p[1], p[2], n[0], n[1], n[2]].map(f32::to_bits), *uv)
                    })
                    .collect();
                let mut met = 0;
                for ((p, n), uv) in batch.positions.iter().zip(&batch.normals).zip(&batch.uvs) {
                    let key = [p[0], p[1], p[2], n[0], n[1], n[2]].map(f32::to_bits);
                    let Some(there) = ends.get(&key) else {
                        continue;
                    };
                    met += 1;
                    // Whole repeats don't show, nor does going all the way round.
                    for i in 0..2 {
                        let whole = there[i] - uv[i];
                        assert!((whole - whole.round()).abs() < 1e-3, "{whole}");
                    }
                }
                assert!(met >= 2, "nothing meets at {}", pair[0].to);
            }
        }
    }
}

#[test]
fn drawn_triangles_face_the_way_they_are_lit() {
    for seed in 1..=20 {
        for page in &bake(&wandering(seed)).pages {
            for b in &page.batches {
                for t in b.indices.as_chunks::<3>().0 {
                    let p = [0, 1, 2].map(|i| v(b.positions[t[i] as usize]));
                    let face = (p[1] - p[0]).cross(p[2] - p[0]).normalize();
                    for i in t {
                        let n = v(b.normals[*i as usize]);
                        assert!((n.length() - 1.0).abs() < 1e-5);
                        assert!(face.dot(n) > 0.8, "{}", face.dot(n));
                    }
                }
            }
        }
    }
}

fn round_track(points: usize, wobble: f32, preset: Preset) -> Source {
    let places: Vec<[f32; 3]> = (0..points)
        .map(|i| {
            let a = i as f32 / points as f32 * std::f32::consts::TAU;
            [a.cos() * 40.0, (a * 2.0).sin() * wobble, a.sin() * 30.0]
        })
        .collect();
    let mut source = along(&places, preset);
    source.path.closed = true;
    source
}

#[test]
fn a_closed_corridor_joins_up_in_place_turn_and_texture() {
    for (preset, wobble) in [
        (Preset::Rails, 3.0),
        (Preset::Pipe, 12.0),
        (Preset::Road, 4.0),
    ] {
        let bake = bake(&round_track(8, wobble, preset));
        let (first, last) = (bake.rings[0], bake.rings[bake.rings.len() - 1]);
        assert_eq!(first.place, last.place);
        assert!((first.frame.right - last.frame.right).length() < 1e-9);
        // No ring turns much more than its neighbours at the join.
        let twist = |i: usize| {
            let (a, b) = (&bake.rings[i], &bake.rings[i + 1]);
            1.0 - a.frame.up.dot(b.frame.up)
        };
        let most = (1..bake.rings.len() - 2).map(twist).fold(0.0, f64::max);
        assert!(twist(bake.rings.len() - 2) <= most * 1.5 + 1e-6);
        closed_up(&bake.solid.positions, &bake.solid.indices);
        let long = bake.track.length();
        let past = bake.track.at(long + 3.0, Ends::Usual).unwrap();
        assert!((past.along - 3.0).abs() < 1e-9);
        // The texture goes round a whole number of times.
        let v = |page: &Page, end: bool| {
            let uvs = page.batches[0].uvs.iter().map(|uv| uv[1]);
            if end {
                uvs.fold(f32::MAX, f32::min)
            } else {
                uvs.fold(f32::MIN, f32::max)
            }
        };
        let around: f32 = bake.pages.iter().map(|p| v(p, false) - v(p, true)).sum();
        assert!((around - around.round()).abs() < 1e-2, "{around}");
    }
}

#[test]
fn an_arc_through_three_places_is_nearly_round() {
    let places: Vec<[f32; 3]> = (0..5)
        .map(|i| {
            let a = i as f32 * std::f32::consts::FRAC_PI_4;
            [a.sin() * 50.0, 0.0, -a.cos() * 50.0]
        })
        .collect();
    let bake = bake(&along(&places, Preset::Road));
    for ring in &bake.rings {
        assert!(
            (ring.place.length() - 50.0).abs() < 0.05,
            "{}",
            ring.place.length()
        );
    }
    assert!((bake.stats.length - 50.0 * std::f64::consts::PI).abs() < 0.1);
}

#[test]
fn the_same_source_bakes_to_the_same_bytes_everywhere() {
    let fnv = |bytes: &[u8]| {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
        })
    };
    let sums: Vec<u64> = (1..=5)
        .map(|seed| {
            let source = wandering(seed);
            let bake = bake(&source);
            let glb = glb::write(&bake, &source.profile, &Inputs::default(), "key").unwrap();
            let track = Track::from_bytes(&bake.track.to_bytes()).unwrap();
            assert_eq!(track, bake.track);
            let solid: Vec<u8> = bake
                .solid
                .positions
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .chain(bake.solid.indices.iter().flat_map(|v| v.to_le_bytes()))
                .collect();
            fnv(&glb) ^ fnv(&bake.track.to_bytes()).rotate_left(1) ^ fnv(&solid).rotate_left(2)
        })
        .collect();
    // Moved on purpose? Then COMPILER_VERSION moves too.
    assert_eq!(sums, SUMS, "{sums:?}");
}

const SUMS: [u64; 5] = [
    6272860829917066483,
    4437941783472616830,
    17525178503399956422,
    17330306906786150308,
    14209285521305711645,
];

#[test]
fn a_damaged_distance_table_is_refused() {
    let bytes = bake(&wandering(3)).track.to_bytes();
    assert!(Track::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    assert!(Track::from_bytes(b"nonsense").is_err());
    let mut other = bytes.clone();
    other[8] = 9;
    assert!(
        Track::from_bytes(&other)
            .unwrap_err()
            .contains("another version")
    );
    for at in (24..bytes.len()).step_by(97) {
        let mut broken = bytes.clone();
        broken[at] ^= 0xFF;
        // Whatever it answers, it doesn't fall over.
        let _ = Track::from_bytes(&broken);
    }
}

#[test]
fn every_preset_bakes_and_says_what_its_lanes_are_for() {
    for preset in Preset::ALL {
        let bake = bake(&along(
            &[[0.0; 3], [10.0, 1.0, -30.0], [0.0, 2.0, -70.0]],
            preset,
        ));
        assert!(!bake.track.lanes().is_empty());
        for lane in bake.track.lanes() {
            assert!(!lane.usage.is_empty());
            let places = bake.track.along_lane(lane, 5.0);
            let gap = places[0].place.distance(places[places.len() - 1].place);
            assert!(gap > 60.0);
            let way = places[1].place - places[0].place;
            assert!(
                way.dot(places[0].forward) > 0.0,
                "{lane:?} faces the wrong way"
            );
        }
    }
}
