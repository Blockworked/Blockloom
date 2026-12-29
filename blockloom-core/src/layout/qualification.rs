//! Paired full previews, including both navigation bakes and materialized actor checks.
use super::*;
use std::time::Instant;

fn courtyard(seed: u32, style: Style) -> Spec {
    let end = 4 + (seed % 17) as i32;
    let id = |i: i32| format!("r{i:02}");
    let link = |a, b, gate| Link {
        a: id(a),
        b: id(b),
        gate,
    };
    // A bent corridor, a loop past the first flower and an optional side room.
    let cells = (0..end)
        .map(|x| [x, 0])
        .chain([[end - 1, 1], [0, 1], [1, 1], [end / 2, -1]]);
    let rooms = cells
        .enumerate()
        .map(|(i, cell)| Room {
            id: id(i as i32),
            cell,
            pinned: i == 0 || i == end as usize,
            style,
        })
        .collect();
    let links = (1..=end)
        .map(|i| link(i - 1, i, i == end - 1))
        .chain([
            link(0, end + 1, false),
            link(end + 1, end + 2, false),
            link(1, end + 2, false),
            link(end / 2, end + 3, false),
        ])
        .collect();
    Spec {
        rooms,
        links,
        seed,
        start: id(0),
        exit: id(end),
        required: 2,
        pickups: vec![id(end + 1), id(end - 2)],
        protected: vec![id(end - 1), id(end)],
        optional: vec![id(end + 3)],
        budget: 100_000,
        ..Spec::default()
    }
}

#[derive(Default)]
struct Samples {
    micros: Vec<u128>,
    decisions: Vec<u32>,
    graphs: BTreeSet<Vec<Link>>,
    placements: BTreeSet<(Vec<Link>, Vec<[i32; 2]>)>,
    unknown: usize,
    rejected: usize,
}

fn percentiles<T: Copy + Ord>(samples: &mut [T]) -> Option<[T; 2]> {
    samples.sort_unstable();
    (!samples.is_empty()).then(|| [50, 95].map(|p| samples[(samples.len() * p).div_ceil(100) - 1]))
}

impl Samples {
    fn record(&mut self, project: &Project, dir: &Path, request: &Spec) {
        let now = Instant::now();
        let result = preview(project, dir, request, None);
        self.micros.push(now.elapsed().as_micros());
        let candidate = match result {
            Ok(c) => c,
            Err(e) => {
                if self.unknown + self.rejected == 0 {
                    eprintln!("First failure at seed {}: {e}", request.seed);
                }
                if e.status == Status::Unknown {
                    self.unknown += 1
                } else {
                    self.rejected += 1
                }
                return;
            }
        };
        let report = candidate.report;
        assert!(report.decisions <= request.budget);
        assert_eq!(report.actors, candidate.project.actors.len());
        assert!(!candidate.files.is_empty());
        // The loop adds two crossings, whichever way the player turns.
        assert_eq!(
            report.route.len(),
            request.rooms.len() - 1,
            "seed {}",
            request.seed
        );
        assert_eq!(report.spec.rooms.len(), request.rooms.len());
        assert!(!report.route.contains(&request.optional[0]));
        for (expected, found) in request.rooms.iter().zip(&report.spec.rooms) {
            if !request.arrange || expected.pinned {
                assert_eq!(expected, found);
            }
        }
        self.decisions.push(report.decisions);
        self.graphs.insert(report.spec.links.clone());
        // New actor IDs and paint choices must not count as new arrangements.
        let cells = report.spec.rooms.iter().map(|r| r.cell).collect();
        self.placements.insert((report.spec.links, cells));
    }

    fn print(&mut self, kit: Style, mode: &str) {
        println!(
            "{kit:?} {mode} accepted={} unknown={} rejected={} input_graphs={} distinct_placements={} p50_p95_preview_us={:?} p50_p95_accepted_decisions={:?}",
            self.decisions.len(),
            self.unknown,
            self.rejected,
            self.graphs.len(),
            self.placements.len(),
            percentiles(&mut self.micros),
            percentiles(&mut self.decisions),
        );
    }
}

#[test]
#[ignore = "800 paired previews with navigation and prefab validation"]
fn baked_courtyards() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let mut project = Project::starter("Courtyards", Mode::TwoD);
    project.actors.clear();
    for kit in [Style::Garden, Style::Stone] {
        let mut manual = Samples::default();
        let mut automatic = Samples::default();
        for seed in 0..200 {
            let fixed = courtyard(seed, kit);
            let mut free = fixed.clone();
            free.arrange = true;
            for r in &mut free.rooms {
                if !r.pinned {
                    r.cell = [0, 0];
                }
            }
            // Alternate the order so neither mode is always measured first.
            if seed % 2 == 0 {
                manual.record(&project, &dir, &fixed);
                automatic.record(&project, &dir, &free);
            } else {
                automatic.record(&project, &dir, &free);
                manual.record(&project, &dir, &fixed);
            }
        }
        manual.print(kit, "fixed");
        automatic.print(kit, "automatic");
        assert_eq!(
            (manual.decisions.len(), automatic.decisions.len()),
            (200, 200)
        );
        assert_eq!(manual.graphs, automatic.graphs);
        assert_eq!(manual.placements.len(), 17);
        assert!(automatic.placements.len() > manual.placements.len());
    }

    // Five of each contradiction per kit. The route budget is one crossing short.
    for seed in 0..40 {
        let mut spec = courtyard(
            seed,
            if (seed / 4) % 2 == 0 {
                Style::Stone
            } else {
                Style::Garden
            },
        );
        spec.arrange = true;
        match seed % 4 {
            0 => spec.pickups[0] = spec.protected[0].clone(),
            1 => spec.optional.push(spec.pickups[1].clone()),
            2 => {
                spec.rooms
                    .iter_mut()
                    .find(|r| r.id == spec.exit)
                    .unwrap()
                    .cell[0] += 1
            }
            _ => spec.intent.as_mut().unwrap().max_steps = spec.rooms.len() as u32 - 3,
        }
        let issue = preview(&project, &dir, &spec, None).unwrap_err();
        assert_eq!(issue.status, Status::Impossible, "seed {seed}: {issue}");
    }
    let mut limited = courtyard(16, Style::Garden);
    limited.arrange = true;
    limited.budget = 2;
    let cutoff = preview(&project, &dir, &limited, None).unwrap_err();
    assert_eq!(cutoff.status, Status::Unknown, "{cutoff}");
    println!("Contradictions 40/40 impossible. Budget cutoff 1/1 unknown.");
    assert!(!dir.exists());
    assert!(project.actors.is_empty());
}
