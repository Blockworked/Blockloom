//! The study's own controls, worked out again here by other means (integer
//! walks and hand tables, never the kernel) and held against the kernel.
//! The counts are the ones study 528's dossier stores.

mod common;

use blockloom_relativity::exact::Ratio;
use blockloom_relativity::model::{Ask, Chart, What, read};
use blockloom_relativity::path::{Between, Event, Path, between};
use blockloom_relativity::puzzle::{Choice, Verdict, judge, log};
use blockloom_relativity::run::{Run, View};
use common::{Hall, n, r};

fn chart(num: i64, den: i64) -> Chart {
    Chart {
        of: None,
        speed: r(num, den),
    }
}

/// R01 and R02: an order only ever turns round when nothing could have gone
/// between the two events.
#[test]
fn charts_reorder_only_what_nothing_links() {
    let (mut flips, mut views) = (0, 0);
    let speeds = [
        (0, 1),
        (3, 5),
        (-3, 5),
        (5, 13),
        (-5, 13),
        (15, 17),
        (-15, 17),
    ];
    for t in -10..=10i64 {
        for x in -12..=12i64 {
            for (num, den) in speeds {
                views += 1;
                let key = chart(num, den).key(Event::new(n(t), n(x))).unwrap();
                assert_eq!(key.sign() as i64, (den * t - num * x).signum());
                if t.signum() * i64::from(key.sign()) < 0 {
                    assert!((t - x) * (t + x) < 0);
                    flips += 1;
                }
            }
        }
    }
    assert_eq!((views, flips), (3675, 504));

    let (mut grid, mut reversed, mut ties_split, mut tied) = (0, 0, 0, 0);
    for t in -17..=17i64 {
        for x in -19..=19i64 {
            let link = between(Event::new(n(0), n(0)), Event::new(n(t), n(x))).unwrap();
            // Told apart by the two light coordinates instead of the lengths.
            let (u, v) = (t - x, t + x);
            let expect = match (u.signum(), v.signum()) {
                (0, 0) => Between::Same,
                (a, b) if a * b < 0 => Between::Apart,
                (a, b) if a == 0 || b == 0 => Between::Signal { later: a + b > 0 },
                (a, _) => Between::Clock { later: a > 0 },
            };
            assert_eq!(link, expect);
            for (num, den) in [(0, 1), (3, 5), (-3, 5), (12, 13), (-12, 13)] {
                grid += 1;
                let label = i64::from(chart(num, den).key(Event::new(n(t), n(x))).unwrap().sign());
                if label != t.signum() {
                    assert_eq!(link, Between::Apart);
                    match (t, label) {
                        (0, _) => ties_split += 1,
                        (_, 0) => tied += 1,
                        _ => reversed += 1,
                    }
                }
            }
        }
    }
    assert_eq!(grid, 6825);
    assert_eq!((reversed, ties_split, tied), (1068, 152, 16));
    assert_eq!(reversed + ties_split + tied, 1236);
}

/// R03: what is seen is what left long enough ago, not what is there now.
#[test]
fn a_look_shows_what_left_earlier() {
    let stamps = [
        (0, "dim"),
        (2, "amber"),
        (3, "dark"),
        (6, "blue"),
        (9, "dim"),
    ];
    let label = |t: i64| {
        stamps
            .iter()
            .rev()
            .find(|(at, _)| *at <= t)
            .map_or("pre", |(_, name)| *name)
    };
    // Two tokens leave every tick and walk a place a tick.
    let walked = |a: i64, b: i64, now: i64, start: i64, kept: bool| {
        let mut tokens: Vec<(i64, i64, &str)> = vec![];
        let mut seen = "?";
        for t in -16..=now {
            for token in &mut tokens {
                token.0 += token.1;
            }
            let shows = if kept && t >= start { label(t) } else { "?" };
            tokens.extend([(a, -1, shows), (a, 1, shows)]);
            if t == now {
                seen = tokens.iter().find(|(x, _, _)| *x == b).map_or("?", |t| t.2);
            }
        }
        seen
    };
    let (mut cases, mut latest_wrong, mut fixed_wrong, mut fixed_cases) = (0, 0, 0, 0);
    for a in [-4, 0, 4] {
        for b in [-3, 0, 2, 4, 6] {
            for now in 0..=13 {
                for start in [-16, 0, 1, 4] {
                    for kept in [true, false] {
                        cases += 1;
                        let want = walked(a, b, now, start, kept);
                        let left = Path::still(n(a))
                            .seen_from(Event::new(n(now), n(b)))
                            .unwrap()
                            .t;
                        let got = if kept && left >= n(start) {
                            label(left.num() as i64)
                        } else {
                            "?"
                        };
                        assert_eq!(got, want);
                        let naive = |delay: i64| {
                            if kept && now - delay >= start {
                                label(now - delay)
                            } else {
                                "?"
                            }
                        };
                        latest_wrong += usize::from(naive(0) != want);
                        fixed_wrong += usize::from(naive(4) != want);
                        if (a - b).abs() == 4 {
                            fixed_cases += 1;
                            assert_eq!(naive(4), want, "a fixed delay is enough here");
                        }
                    }
                }
            }
        }
    }
    assert_eq!(
        (cases, latest_wrong, fixed_wrong, fixed_cases),
        (1680, 545, 412, 336)
    );
}

/// R05: two clocks that part and meet can differ, and where they ended up
/// doesn't say by how much.
#[test]
fn a_clock_counts_the_way_it_went() {
    let legs = [
        (5, 0, 5),
        (5, 3, 4),
        (13, 5, 12),
        (13, 12, 5),
        (17, 8, 15),
        (25, 7, 24),
    ];
    let (mut paths, mut readings) = (0, 0);
    for (t1, d1, p1) in legs {
        for (t2, d2, p2) in legs {
            for side in [-1, 1] {
                paths += 1;
                let path = Path::new(
                    Event::new(n(0), n(0)),
                    &[(n(t1), n(d1)), (n(t2), n(side * d2))],
                )
                .unwrap();
                for t in 0..=t1 + t2 {
                    readings += 1;
                    let want = r(t.min(t1) * p1 * t2 + (t - t1).max(0) * p2 * t1, t1 * t2);
                    let got = path.gained(n(0), n(t)).unwrap();
                    assert!(got.is_exact());
                    assert!((got.approx() - want.approx()).abs() < 1e-12);
                }
            }
        }
    }
    assert_eq!((paths, readings), (72, 1944));
    let trip = |far: i64| {
        let path = Path::new(Event::new(n(0), n(0)), &[(n(5), n(far)), (n(5), n(-far))]).unwrap();
        path.gained(n(0), n(10)).unwrap().approx()
    };
    assert_eq!((trip(0), trip(3), trip(4)), (10.0, 8.0, 6.0));
    // Its clock reads 5 at 6.25, between two whole beats.
    let path = Path::new(Event::new(n(0), n(0)), &[(n(5), n(3)), (n(5), n(-3))]).unwrap();
    assert_eq!(path.gained(n(0), r(25, 4)).unwrap().approx(), 5.0);
    assert!(path.gained(n(0), r(6249, 1000)).unwrap().approx() < 5.0);
}

/// Two walkers set off a place a beat and the desk notes who steps on it.
fn walk(left: i64, right: i64, delays: (i64, i64), desk: i64, until: i64) -> Vec<(i64, String)> {
    let (mut a, mut b) = (left, right);
    let mut came = vec![];
    for t in 0..=until {
        let mut hits = String::new();
        if t >= delays.0 && a == desk {
            hits.push('A');
        }
        if t >= delays.1 && b == desk {
            hits.push('B');
        }
        if !hits.is_empty() {
            came.push((t, hits));
        }
        a += i64::from(t >= delays.0);
        b -= i64::from(t >= delays.1);
    }
    came
}

/// R07: what comes, and together with what, is the same however the time is
/// cut up and whatever order the scene lists things in.
#[test]
fn arrivals_do_not_depend_on_steps_or_order() {
    let (mut layouts, mut ties) = (0, 0);
    for d in 2..=7i64 {
        for x in 1 - d..d {
            for delay in 0..=4i64 {
                layouts += 1;
                let want = walk(-d, d, (0, delay), x, 4 * d + 8);
                ties += usize::from(want.len() == 1);
                let hall = Hall::new((4 * d + 8) as f64)
                    .lamp("A", -d as f64, &[0.0])
                    .lamp("B", d as f64, &[delay as f64])
                    .observer("Desk", x as f64, &[])
                    .ask("First", "arrived_first", "Desk");
                let model = hall.model();
                for turn in 1..hall.records.len() {
                    let mut moved = hall.records.clone();
                    moved.rotate_left(turn);
                    let other = read(&serde_json::Value::Array(moved)).unwrap().unwrap();
                    assert_eq!(other.digest, model.digest);
                    assert_eq!(other.planned, model.planned);
                }
                for step in [1, 2, 7, 11] {
                    let mut run = Run::new(&model);
                    let mut came: Vec<(i64, String)> = vec![];
                    let mut note = |range: std::ops::Range<usize>| {
                        for planned in &model.planned[range] {
                            if let What::Arrived { signal, .. } = planned.what {
                                let name = model.signal_name(signal);
                                let t = planned.at.t.num() as i64;
                                match came.last_mut() {
                                    Some((at, names)) if *at == t => names.push_str(&name),
                                    _ => came.push((t, name)),
                                }
                            }
                        }
                    };
                    note(0..run.accepted());
                    while !run.is_over(&model) {
                        note(run.advance(&model, step * 1_000_000));
                    }
                    assert_eq!(came, want);
                }
                let question = &model.questions[0];
                let verdict = judge(&model, question, &log(&model, 0, model.length).unwrap());
                let first = match want[0].1.as_str() {
                    "A" => Choice::Signal(0),
                    "B" => Choice::Signal(1),
                    _ => Choice::Together,
                };
                assert_eq!(verdict, Ok(Verdict::Known(first)));
            }
        }
    }
    assert_eq!((layouts, ties), (240, 17));
}

/// R10: the cabinet opens for a traveller who is there, whose own clock fits
/// and whose record holds the right signal. Leaving any one out is a mistake
/// the study counted.
#[test]
fn a_local_act_needs_its_own_clock_and_its_own_record() {
    let (mut cases, mut eligible, mut hall_clock_wrong, mut elsewhere, mut not_yet) =
        (0, 0, 0, 0, 0);
    for (far, age) in [(0.0, 10), (3.0, 8), (4.0, 6)] {
        for here in [true, false] {
            // A lamp at the cabinet that has flashed by then, or hasn't.
            let model = Hall::new(20.0)
                .lamp("Amber", 0.0, &[if here { 1.0 } else { 11.0 }])
                .lamp("Indigo", 0.0, &[if here { 2.0 } else { 12.0 }])
                .observer("Lin", 0.0, &[(5.0, far), (5.0, -far)])
                .observer("Balcony", 6.0, &[])
                .model();
            let lin = model.observer_named("Lin").unwrap();
            let counted = model.observers[lin].path.gained(n(0), n(10)).unwrap();
            assert_eq!(counted.approx(), f64::from(age));
            let record = log(&model, lin, n(10)).unwrap();
            let holds = |lamp: &str| {
                let lamp = model.lamp_named(lamp).unwrap();
                record
                    .seen
                    .iter()
                    .any(|(s, _)| model.signals[*s].lamp == lamp)
            };
            for lower in 5..=10 {
                for upper in (8..=12).filter(|u| *u > lower) {
                    for actor in ["Lin", "Rue"] {
                        for station in ["cabinet", "balcony"] {
                            for shown in ["Amber", "Indigo"] {
                                cases += 1;
                                let fits = |clock: f64| {
                                    clock >= f64::from(lower) && clock < f64::from(upper)
                                };
                                let who = actor == "Lin" && shown == "Amber";
                                let place = model.observers[lin].path.place(n(10)).unwrap();
                                let at = if station == "cabinet" { n(0) } else { n(6) };
                                let ok =
                                    who && place == at && holds(shown) && fits(counted.approx());
                                let hand = who
                                    && station == "cabinet"
                                    && here
                                    && (lower..upper).contains(&age);
                                assert_eq!(ok, hand);
                                eligible += usize::from(ok);
                                if who && station == "cabinet" && here && fits(10.0) != ok {
                                    hall_clock_wrong += 1;
                                }
                                let clock = fits(counted.approx());
                                elsewhere +=
                                    usize::from(who && station == "balcony" && here && clock);
                                not_yet +=
                                    usize::from(who && station == "cabinet" && !here && clock);
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(cases, 1152);
    assert_eq!(
        (eligible, hall_clock_wrong, elsewhere, not_yet),
        (38, 26, 38, 38)
    );
}

/// R13: stopping anywhere, saving and opening again ends in the same place,
/// whoever is watching.
#[test]
fn every_cut_saves_and_opens_to_the_same_end() {
    let mut cuts = 0;
    for legs in 1..=6usize {
        for mask in 0..1u32 << legs {
            let mut way = vec![];
            for i in 0..legs {
                let side = if i % 2 == 0 { 3.0 } else { -3.0 };
                way.push((5.0, if mask >> i & 1 == 1 { side } else { 0.0 }));
            }
            let model = Hall::new(5.0 * legs as f64 + 12.0)
                .lamp("Blue", -4.0, &[0.0, 5.5])
                .lamp("Green", 7.0, &[1.0])
                .observer("Walker", 0.0, &way)
                .observer("Bell", 2.0, &[])
                .ask("Order", "sent_first", "Bell")
                .model();
            let walker = model.observer_named("Walker").unwrap();
            let clock = model.observers[walker]
                .path
                .gained(n(0), n(5 * legs as i64))
                .unwrap();
            let hand: u32 = (0..legs)
                .map(|i| if mask >> i & 1 == 1 { 4 } else { 5 })
                .sum();
            assert_eq!(clock.approx(), f64::from(hand));
            let bell = model.questions[0].at;
            let look = |from: usize| View {
                from,
                running: false,
                replay: None,
                chart: None,
            };
            let finish = |mut run: Run| {
                while !run.is_over(&model) {
                    run.advance(&model, 250_000);
                    for choice in 1..=3 {
                        let _ = run.answer(&model, &look(bell), 0, choice);
                    }
                }
                run.fingerprint()
            };
            let whole = finish(Run::new(&model));
            let mut run = Run::new(&model);
            for cut in 0..=model.length.num() {
                let text = serde_json::to_string(&run.save(&model, &look(walker))).unwrap();
                let (back, view) =
                    Run::open(&model, &serde_json::from_str(&text).unwrap()).unwrap();
                assert_eq!(back.fingerprint(), run.fingerprint(), "cut {cut}");
                assert_eq!(view.from, walker);
                assert_eq!(finish(back), whole);
                cuts += 1;
                for _ in 0..4 {
                    run.advance(&model, 250_000);
                    for choice in 1..=3 {
                        let _ = run.answer(&model, &look(bell), 0, choice);
                    }
                }
            }
        }
    }
    assert_eq!(cuts, (1..=6).map(|l| (1 << l) * (5 * l + 13)).sum::<i32>());
}

/// R15 and its review V7: the two-impression press, all 5,760 of them.
#[test]
fn the_press_prints_what_came_first() {
    let mut prints = [0; 5];
    let (mut shortcut, mut by_sending, mut by_hall_clock) = (0, 0, 0);
    let marks = |came: &[(i64, String)], until: i64| match came.first() {
        Some((t, names)) if *t <= until => match names.as_str() {
            "A" => 0,
            "B" => 1,
            _ => 2,
        },
        _ => 3,
    };
    for d in 2..=5i64 {
        for h in -1..=1i64 {
            for q in -2..=2i64 {
                let model = Hall::new(40.0)
                    .lamp("A", -d as f64, &[2.0])
                    .lamp("B", d as f64, &[(2 + h) as f64])
                    .observer("Bench", q as f64, &[])
                    .ask("First", "arrived_first", "Bench")
                    .model();
                let came = walk(-d, d, (2, 2 + h), q, 40);
                let even = walk(-d, d, (2, 2), q, 40);
                for deadline in [2, 4, 6, 8] {
                    let record = log(&model, 0, n(deadline)).unwrap();
                    let inked = match judge(&model, &model.questions[0], &record).unwrap() {
                        Verdict::Known(Choice::Signal(s)) => s,
                        Verdict::Known(Choice::Together) => 2,
                        Verdict::Waiting { gap: false } => 3,
                        other => panic!("{other:?}"),
                    };
                    assert_eq!(inked, marks(&came, deadline));
                    let sent = match h {
                        1 => 0,
                        -1 => 1,
                        _ => 2,
                    };
                    let sent = if 2 + h.min(0) <= deadline { sent } else { 3 };
                    for (far, age) in [(0, 10), (3, 8), (4, 6)] {
                        for k in [1, 2] {
                            let path = Path::new(
                                Event::new(n(0), n(0)),
                                &[(n(5 * k), n(far * k)), (n(5 * k), n(-far * k))],
                            )
                            .unwrap();
                            let clock = path.gained(n(0), n(10 * k)).unwrap();
                            for cure in [5, 7, 9, 12] {
                                let dry = clock.approx() >= cure as f64;
                                assert_eq!(dry, age * k >= cure);
                                let out = |mark: usize, dry: bool| if dry { mark } else { 4 };
                                let print = out(inked, dry);
                                prints[print] += 1;
                                let easy = out(marks(&even, deadline), dry);
                                shortcut += usize::from(easy == print);
                                by_sending += usize::from(out(sent, dry) != print);
                                by_hall_clock += usize::from(out(inked, 10 * k >= cure) != print);
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(prints, [1332, 1368, 144, 1476, 1440]);
    assert_eq!(prints.iter().sum::<usize>(), 5760);
    assert_eq!((by_sending, by_hall_clock), (2988, 720));
    // V7: taking the two flashes for simultaneous gets most of them right, so
    // these fixtures alone can't show that anyone has understood.
    assert_eq!(shortcut, 5292);
    // And the edit that tells the two ideas apart.
    let first = |h: i64| {
        let model = Hall::new(20.0)
            .lamp("A", -3.0, &[2.0])
            .lamp("B", 3.0, &[(2 + h) as f64])
            .observer("Bench", 1.0, &[])
            .ask("First", "arrived_first", "Bench")
            .model();
        judge(&model, &model.questions[0], &log(&model, 0, n(8)).unwrap()).unwrap()
    };
    assert_eq!(
        [first(1), first(2), first(3)],
        [
            Verdict::Known(Choice::Signal(1)),
            Verdict::Known(Choice::Together),
            Verdict::Known(Choice::Signal(0)),
        ]
    );
}

/// The judge's certainty against every way the unseen could have gone.
#[test]
fn an_answer_is_certain_exactly_when_every_way_agrees() {
    let quarter = |q: i64| r(q, 4);
    let (mut asked, mut known, mut never) = (0, 0, 0);
    for (ask, at) in [
        ("sent_first", "Desk"),
        ("sent_first", "Rider"),
        ("arrived_first", "Rider"),
    ] {
        for (fa, fb) in [(0, 0), (1, 4), (3, 1), (5, 2), (2, 6)] {
            for from in [0, 4, 7] {
                for chart in ["", "Rider"] {
                    let model = Hall::new(12.0)
                        .lamp("A", -2.0, &[f64::from(fa)])
                        .lamp("B", 4.0, &[f64::from(fb)])
                        .observer("Desk", 1.0, &[])
                        .set("log_from", from.into())
                        .observer("Rider", -1.0, &[(8.0, 4.0)])
                        .set("log_from", from.into())
                        .ask("Order", ask, at)
                        .set("chart", chart.into())
                        .model();
                    let question = &model.questions[0];
                    let path = &model.observers[question.at].path;
                    for now in 0..=12 {
                        let record = log(&model, question.at, n(now)).unwrap();
                        let ways = |signal: usize| -> Vec<Ratio> {
                            let s = &model.signals[signal];
                            if record.seen.iter().any(|(seen, _)| *seen == signal) {
                                return vec![s.sent.t];
                            }
                            (0..=48)
                                .map(quarter)
                                .filter(|t| *t <= model.lamps[s.lamp].latest)
                                .filter(|t| {
                                    let came = path.reached_by(Event::new(*t, s.sent.x)).unwrap().t;
                                    came < n(from) || came > n(now)
                                })
                                .collect()
                        };
                        let rank = |signal: usize, t: Ratio| {
                            let sent = Event::new(t, model.signals[signal].sent.x);
                            if question.ask == Ask::SentFirst {
                                question.chart.key(sent).unwrap()
                            } else {
                                path.reached_by(sent).unwrap().t
                            }
                        };
                        let mut answers = vec![];
                        for a in ways(0) {
                            for b in ways(1) {
                                let answer = match rank(0, a).cmp(&rank(1, b)) {
                                    std::cmp::Ordering::Less => Choice::Signal(0),
                                    std::cmp::Ordering::Equal => Choice::Together,
                                    std::cmp::Ordering::Greater => Choice::Signal(1),
                                };
                                if !answers.contains(&answer) {
                                    answers.push(answer);
                                }
                            }
                        }
                        asked += 1;
                        match judge(&model, question, &record).unwrap() {
                            Verdict::Known(choice) => {
                                known += 1;
                                assert_eq!(answers, [choice]);
                            }
                            verdict => {
                                never += usize::from(verdict == Verdict::CantKnow);
                                assert!(answers.len() > 1, "{answers:?} at {now} from {from}");
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(asked, 1170);
    assert!(known > 300 && never > 15, "{known} {never}");
}
