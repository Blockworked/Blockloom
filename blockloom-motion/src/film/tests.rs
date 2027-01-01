use super::*;

/// A made-up clip: a wall with a pattern, and a lamp on a rod in front.
struct Lamp {
    /// The turn in every picture, degrees.
    turns: Vec<f64>,
    /// How far the camera wandered by each.
    shake: f64,
    /// A post that hides part of it from picture to picture.
    post: Option<[f64; 2]>,
}

const WIDE: usize = 320;
const HIGH: usize = 240;
const PIVOT: Spot = [160.0, 40.0];
const FAR: f64 = 120.0;

/// Numbers that look thrown together and are the same every time.
fn grit(x: i64, y: i64) -> f64 {
    let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)) as u64;
    let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xff) as f64
}

fn wall(x: f64, y: f64) -> f64 {
    let (a, b) = ((x / 11.0).floor() as i64, (y / 11.0).floor() as i64);
    70.0 + grit(a, b) * 0.3
}

impl Lamp {
    fn shade(&self, n: u32, x: f64, y: f64) -> f64 {
        let off = self.shake * f64::from(n) / self.turns.len() as f64;
        let (x, y) = (x + off, y);
        if self.post.is_some_and(|[a, b]| x > a && x < b) {
            return 35.0;
        }
        let turn = self.turns[n as usize].to_radians();
        let (dx, dy) = (x - PIVOT[0], y - PIVOT[1]);
        // In the lamp's own frame: along the rod and across it.
        let along = dx * turn.sin() + dy * turn.cos();
        let across = dx * turn.cos() - dy * turn.sin();
        if (along - FAR).abs() < 22.0 && across.abs() < 16.0 {
            let bright = (across / 8.0).floor() as i64 + (along / 9.0).floor() as i64;
            return if bright.rem_euclid(2) == 0 {
                230.0
            } else {
                120.0
            };
        }
        if along > 0.0 && along < FAR && across.abs() < 1.5 {
            return 20.0;
        }
        wall(x, y)
    }
}

impl Reel for Lamp {
    fn picture(&mut self, n: u32) -> Result<Gray, String> {
        let mut shades = Vec::with_capacity(WIDE * HIGH);
        for y in 0..HIGH {
            for x in 0..WIDE {
                // Four looks a pixel, as a lens would mix them, and some noise.
                let all = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
                let sum: f64 = all
                    .iter()
                    .map(|(a, b)| self.shade(n, x as f64 + a - 0.5, y as f64 + b - 0.5))
                    .sum();
                let noise = (grit(x as i64 + 977 * i64::from(n), y as i64) - 128.0) / 32.0;
                shades.push((sum / 4.0 + noise).clamp(0.0, 255.0) as u8);
            }
        }
        Ok(Gray {
            wide: WIDE,
            high: HIGH,
            shades,
        })
    }
}

fn swing(pictures: u32) -> Vec<f64> {
    (0..pictures)
        .map(|n| {
            let t = f64::from(n) / 30.0;
            30.0 * (-0.25 * t).exp() * (4.2 * t).cos()
        })
        .collect()
}

fn place(turn: f64) -> Spot {
    let turn = turn.to_radians();
    [PIVOT[0] + FAR * turn.sin(), PIVOT[1] + FAR * turn.cos()]
}

fn film(pictures: u32) -> Film {
    Film {
        sha256: "a".into(),
        size: [WIDE as u32, HIGH as u32],
        pictures,
        rate: 30.0,
        to: pictures - 1,
        held: true,
        pivot: Some(PIVOT),
        mark: Mark {
            fixes: vec![(0, place(30.0))],
            half: 13,
        },
        ..Film::default()
    }
}

fn go(film: &Film, lamp: &mut Lamp) -> Result<Seen, String> {
    film.follow(Follows::Turn, lamp, &mut |_, _| true)
}

#[test]
fn a_lamp_is_followed_to_a_part_of_a_degree() {
    let mut lamp = Lamp {
        turns: swing(60),
        shake: 0.0,
        post: None,
    };
    let film = film(60);
    let seen = go(&film, &mut lamp).unwrap();
    assert!(seen.lost.is_empty(), "{:?}", seen.lost);
    assert!(seen.signs.iter().all(|s| !s.stops), "{:?}", seen.signs);
    assert!(seen.still > 8 && seen.shake < 0.5, "{}", seen.shake);
    let track = film.track(Follows::Turn, &seen, "m").unwrap();
    let (lead, _) = film.lead(Follows::Turn, &seen).unwrap();
    assert!(lead < 0.02, "{lead}");
    for (n, v) in &track.samples[1..] {
        let n = ((f64::from(*n) / 1000.0 + lead) * 30.0).round();
        let off = v - lamp.turns[n as usize];
        assert!(off.abs() < 0.4, "picture {n}: {off}");
    }
    assert_eq!(
        (track.rate, track.touches.clone()),
        (Some(1000.0), Touches::No)
    );
    let start = film.start(&track).unwrap();
    assert!((start.at.unwrap() - 30.0).abs() < 0.3 && start.speed == 0.0);
}

#[test]
fn what_is_hidden_is_not_made_up() {
    let mut lamp = Lamp {
        turns: swing(45),
        shake: 0.0,
        post: Some([150.0, 186.0]),
    };
    let mut film = film(45);
    film.masks = vec![Mask {
        from: 0,
        to: 44,
        low: [146.0, 0.0],
        high: [190.0, 240.0],
    }];
    let seen = go(&film, &mut lamp).unwrap();
    assert!(seen.lost.len() > 3 && seen.places.len() > 6, "{seen:?}");
    for p in &seen.places {
        let truth = place(lamp.turns[p.picture as usize]);
        let off = (p.at[0] - truth[0]).hypot(p.at[1] - truth[1]);
        assert!(off < 1.5, "picture {}: {off}", p.picture);
    }
    let track = film.track(Follows::Turn, &seen, "m").unwrap();
    assert!(track.samples.len() < 45);
}

#[test]
fn a_mark_that_bounces_off_something_isnt_lost() {
    // 16 pixels a picture one way, and then as fast the other way.
    let turn = |n: i32| f64::from((n - 21).abs()) * 7.5 - 22.5;
    let mut lamp = Lamp {
        turns: (0..28).map(|n| turn(n.max(14))).collect(),
        shake: 0.0,
        post: None,
    };
    let seen = self::go(&film(28), &mut lamp).unwrap();
    assert!(seen.lost.is_empty(), "{:?}", seen.lost);
    for p in &seen.places {
        let off = film(28).turn(p.at).unwrap().to_degrees() - lamp.turns[p.picture as usize];
        assert!(off.abs() < 0.5, "picture {}: {off}", p.picture);
    }
}

#[test]
fn when_it_is_let_go_is_told_to_a_part_of_a_picture() {
    for go in [0.1, 7.4, 8.9] {
        let mut lamp = Lamp {
            turns: (0..50)
                .map(|n| {
                    let t = ((f64::from(n) - go) / 30.0).max(0.0);
                    30.0 * (4.2 * t).cos()
                })
                .collect(),
            shake: 0.0,
            post: None,
        };
        let film = film(50);
        let seen = self::go(&film, &mut lamp).unwrap();
        let (lead, held) = film.lead(Follows::Turn, &seen).unwrap();
        assert!((lead - go / 30.0).abs() < 0.006, "{go}: {lead}");
        assert!((held - 30.0).abs() < 0.3, "{held}");
        let track = film.track(Follows::Turn, &seen, "m").unwrap();
        assert_eq!(track.samples[0].0, 0);
        assert_eq!(
            film.start(&track).unwrap().at,
            Some((held * 1e4).round() / 1e4)
        );
    }
}

#[test]
fn a_camera_that_moves_is_refused() {
    let mut lamp = Lamp {
        turns: swing(40),
        shake: 9.0,
        post: None,
    };
    let film = film(40);
    let seen = go(&film, &mut lamp).unwrap();
    assert!(seen.shake > 4.0, "{}", seen.shake);
    let why = film.track(Follows::Turn, &seen, "m").unwrap_err();
    assert!(why.contains("camera moves"), "{why}");
}

#[test]
fn a_wrong_pivot_or_no_scale_shows() {
    let mut lamp = Lamp {
        turns: swing(40),
        shake: 0.0,
        post: None,
    };
    let mut film = film(40);
    film.pivot = Some([120.0, 90.0]);
    let seen = go(&film, &mut lamp).unwrap();
    let says = |word: &str| seen.signs.iter().any(|s| s.says.contains(word));
    assert!(
        says("nearer to the pivot") && says("no depth"),
        "{:?}",
        seen.signs
    );

    film.stands = Some(place(0.0));
    let seen = film
        .follow(Follows::Slide, &mut lamp, &mut |_, _| true)
        .unwrap();
    let why = film.track(Follows::Slide, &seen, "m").unwrap_err();
    assert!(why.contains("how large"), "{why}");

    // A slip is put right by hand, and both sides then meet.
    film.mark.fixes.push((39, place(lamp.turns[39])));
    film.pivot = Some(PIVOT);
    let seen = go(&film, &mut lamp).unwrap();
    assert!(seen.lost.is_empty(), "{:?}", seen.lost);
}

#[test]
fn a_hit_is_told_from_turning_back() {
    // Swings, and comes off something at 10 degrees below with half its speed.
    let (mut x, mut v) = (35.0f64, 0.0f64);
    let (mut turns, mut truth) = (vec![35.0], vec![]);
    for n in 1..90u32 {
        for _ in 0..200 {
            let dt = 1.0 / 30.0 / 200.0;
            v += (-18.0 * x - 0.2 * v) * dt;
            x += v * dt;
            if x < -10.0 && v < 0.0 {
                (x, v) = (-10.0, -0.5 * v);
                truth.push(n);
            }
        }
        turns.push(x);
    }
    let samples: Vec<(u32, f64)> = turns
        .iter()
        .enumerate()
        .map(|(n, v)| (n as u32, v + (grit(n as i64, 3) - 128.0) / 1280.0))
        .collect();
    let (found, _) = hits(&samples, 0.3, 1.0 / 30.0, Follows::Turn);
    let clear = truth.len().min(2);
    assert!(clear >= 1 && found.len() >= clear, "{truth:?} {found:?}");
    for (a, b) in truth.iter().zip(&found) {
        assert!(a.abs_diff(*b) <= 1, "{truth:?} {found:?}");
    }
    let free: Vec<(u32, f64)> = swing(90)
        .iter()
        .enumerate()
        .map(|(n, v)| (n as u32, v + (grit(n as i64, 5) - 128.0) / 1280.0))
        .collect();
    assert_eq!(hits(&free, 0.3, 1.0 / 30.0, Follows::Turn).0, [0; 0]);
}
