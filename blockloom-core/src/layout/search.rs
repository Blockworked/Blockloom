//! Search only decisions that can affect the objective. Styles share a footprint.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

type Cell = [i32; 2];

struct Budget<'a> {
    left: u32,
    canceled: &'a AtomicBool,
}

impl Budget<'_> {
    fn take(&mut self) -> Result<bool, Issue> {
        if self.canceled.load(Ordering::Relaxed) {
            return Err(Issue::unknown(
                "Canceled",
                "Preview again to start a new search",
            ));
        }
        if self.left == 0 {
            return Ok(false);
        }
        self.left -= 1;
        Ok(true)
    }
}

// Separate room streams keep unrelated decoration choices stable across edits.
fn rank(seed: u32, id: &str, cell: Cell) -> u32 {
    let mut x = seed ^ 0x811c9dc5;
    for b in id
        .bytes()
        .chain(cell.into_iter().flat_map(i32::to_le_bytes))
    {
        x = (x ^ u32::from(b)).wrapping_mul(0x01000193);
    }
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^ (x >> 16)
}

fn distance([a, b]: Cell, [x, y]: Cell) -> i32 {
    (a - x).abs() + (b - y).abs()
}

struct Grid<'a> {
    spec: &'a Spec,
    cells: Vec<Option<Cell>>,
    hops: Vec<Vec<i32>>,
    pinned_ports: Vec<Option<kit::Entrances>>,
}

impl<'a> Grid<'a> {
    fn new(spec: &'a Spec, prior: Option<&Spec>) -> Self {
        let n = spec.rooms.len();
        let mut hops = vec![vec![100; n]; n];
        let mut cells = vec![None; n];
        let mut by_id = BTreeMap::new();
        for (i, r) in spec.rooms.iter().enumerate() {
            by_id.insert(&r.id, i);
            hops[i][i] = 0;
            if r.pinned {
                cells[i] = Some(r.cell);
            }
        }
        // Translation is only free on a uniform site.
        if cells.iter().all(Option::is_none) && terrain::site(spec).is_none() {
            cells[by_id[&spec.start]] = Some([0, 0]);
        }
        for link in &spec.links {
            let (a, b) = (by_id[&link.a], by_id[&link.b]);
            hops[a][b] = 1;
            hops[b][a] = 1;
        }
        for k in 0..n {
            for i in 0..n {
                for j in 0..n {
                    hops[i][j] = hops[i][j].min(hops[i][k] + hops[k][j]);
                }
            }
        }
        let pinned_ports = spec
            .rooms
            .iter()
            .map(|r| {
                let previous = prior?;
                let old = previous.rooms.iter().find(|old| old.id == r.id)?;
                (r.pinned || old.pinned).then(|| kit::entrances(previous, old))
            })
            .collect();
        Self {
            spec,
            cells,
            hops,
            pinned_ports,
        }
    }
    fn face(&self, i: usize, j: usize, from: Cell, to: Cell) -> bool {
        let Some(ports) = &self.pinned_ports[i] else {
            return true;
        };
        let step = [to[0] - from[0], to[1] - from[1]];
        let (a, b) = (&self.spec.rooms[i].id, &self.spec.rooms[j].id);
        self.spec.links.iter().any(|link| {
            ((&link.a == a && &link.b == b) || (&link.a == b && &link.b == a))
                && ports.get(&step) == Some(&link.gate)
        })
    }
    fn fits(&self, i: usize, c: Cell) -> bool {
        c.iter().all(|v| (-32..=32).contains(v))
            && terrain::site(self.spec).is_none_or(|site| site.admits(self.spec.seed, c))
            && self.cells.iter().enumerate().all(|(j, at)| {
                i == j
                    || at.is_none_or(|other| {
                        let d = distance(c, other);
                        d != 0
                            && d <= self.hops[i][j]
                            && d % 2 == self.hops[i][j] % 2
                            && (self.hops[i][j] != 1
                                || (self.face(i, j, c, other) && self.face(j, i, other, c)))
                    })
            })
    }

    fn embed(&mut self, budget: &mut Budget) -> Result<Verdict, Issue> {
        let mut next = None;
        if self.cells.iter().all(Option::is_none) {
            let i = self
                .spec
                .rooms
                .iter()
                .position(|r| r.id == self.spec.start)
                .expect("validated start");
            let domain: Vec<_> = (-32..=32)
                .flat_map(|x| (-32..=32).map(move |y| [x, y]))
                .filter(|c| self.fits(i, *c))
                .collect();
            next = Some((i, domain));
        }
        for (i, here) in self.cells.iter().enumerate() {
            if here.is_some() {
                continue;
            }
            let Some([x, y]) = self
                .cells
                .iter()
                .enumerate()
                .find_map(|(j, c)| if self.hops[i][j] == 1 { *c } else { None })
            else {
                continue;
            };
            let domain: Vec<_> = [[x + 1, y], [x - 1, y], [x, y + 1], [x, y - 1]]
                .into_iter()
                .filter(|c| self.fits(i, *c))
                .collect();
            if domain.is_empty() {
                return Ok(Verdict::Rejected);
            }
            if next
                .as_ref()
                .is_none_or(|(_, old): &(usize, Vec<Cell>)| domain.len() < old.len())
            {
                next = Some((i, domain));
            }
        }
        let Some((i, mut domain)) = next else {
            return Ok(if self.cells.iter().all(Option::is_some) {
                Verdict::Placed
            } else {
                Verdict::Rejected
            });
        };
        if domain.len() > 4 {
            domain.sort_by_cached_key(|c| {
                (
                    distance([0, 0], *c),
                    rank(self.spec.seed, &self.spec.rooms[i].id, *c),
                )
            });
        } else {
            domain.sort_by_key(|c| rank(self.spec.seed, &self.spec.rooms[i].id, *c));
        }
        for c in domain {
            if !budget.take()? {
                return Ok(Verdict::Cutoff);
            }
            self.cells[i] = Some(c);
            match self.embed(budget)? {
                Verdict::Rejected => self.cells[i] = None,
                result => return Ok(result),
            }
        }
        Ok(Verdict::Rejected)
    }
}

enum Verdict {
    Placed,
    Rejected,
    Cutoff,
}

fn styles(spec: &mut Spec) {
    let prefer = spec
        .intent
        .as_ref()
        .filter(|i| i.weight > 0)
        .map_or(Style::Either, |i| i.prefer);
    for r in &mut spec.rooms {
        if r.style == Style::Either {
            r.style = match prefer {
                Style::Either if rank(spec.seed, &r.id, [0, 0]).is_multiple_of(2) => Style::Garden,
                Style::Either => Style::Stone,
                style => style,
            };
        }
    }
}

pub(super) struct Plan {
    pub resolved: Spec,
    pub decisions: u32,
    pub optimal: bool,
}

pub(super) fn solve(
    mut request: Spec,
    existing: Option<(&Spec, usize)>,
    cancel: &AtomicBool,
) -> Result<Plan, Issue> {
    let mut budget = Budget {
        left: request.budget,
        canceled: cancel,
    };
    let options = request
        .intent
        .as_mut()
        .map(|i| std::mem::take(&mut i.shortcuts))
        .unwrap_or_default();
    styles(&mut request);
    let mut best: Option<(i64, Spec)> = None;
    let mut failure = None;
    let mut complete = true;
    for mask in 0..(1usize << options.len()) {
        if !budget.take()? {
            complete = false;
            break;
        }
        let mut plan = request.clone();
        for (j, link) in options.iter().enumerate() {
            if mask & (1 << j) != 0 {
                plan.links.push(link.clone());
            }
        }
        plan.links.sort();
        let check = || {
            let proof = progress::check(&plan, &plan.links)?;
            // Each port splits one wall into two members.
            let count = existing.map(|(_, count)| count).unwrap_or_else(|| {
                13 * plan.rooms.len() + 2 * plan.links.len() + game::actor_count(&plan)
            });
            assess(&plan, count, &proof)
        };
        let score = match check() {
            Ok(score) => score,
            Err(e) if e.status == Status::Impossible => {
                failure.get_or_insert(e);
                continue;
            }
            Err(e) => return Err(e),
        };
        if best.as_ref().is_some_and(|(prior, _)| *prior >= score) {
            continue;
        }
        if plan.arrange {
            let mut grid = Grid::new(&plan, existing.map(|(spec, _)| spec));
            if grid
                .cells
                .iter()
                .enumerate()
                .any(|(i, c)| c.is_some_and(|v| !grid.fits(i, v)))
            {
                failure.get_or_insert_with(|| {
                    Issue::impossible(
                        "Placement",
                        "Pins cannot meet along this graph: move or unpin a room",
                    )
                });
                continue;
            }
            match grid.embed(&mut budget)? {
                Verdict::Placed => {
                    let cells = grid.cells;
                    for (r, cell) in plan.rooms.iter_mut().zip(cells) {
                        r.cell = cell.expect("placed grid is complete");
                    }
                    plan.arrange = false;
                }
                Verdict::Rejected => {
                    failure.get_or_insert_with(|| {
                        Issue::impossible(
                            "Placement",
                            "No placement fits this site: lower the terrain limit, remove a link or release a pin",
                        )
                    });
                    continue;
                }
                Verdict::Cutoff => {
                    complete = false;
                    break;
                }
            }
        } else if let Err(e) = check_cells(&plan) {
            failure.get_or_insert(e);
            continue;
        }
        best = Some((score, plan));
    }
    if let Some((_, resolved)) = best {
        return Ok(Plan {
            resolved,
            decisions: request.budget - budget.left,
            optimal: complete,
        });
    }
    if !complete {
        return Err(Issue::unknown(
            "Search",
            format!(
                "No layout found in {} decisions: increase the search budget or add pins",
                request.budget
            ),
        ));
    }
    Err(failure
        .unwrap_or_else(|| Issue::unknown("Layout", "No verified proposal: review the room graph")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn solve_request(s: &Spec) -> Result<Plan, Issue> {
        solve(canonical(s)?, None, &AtomicBool::new(false))
    }
    fn path(n: usize) -> Spec {
        let mut s = Spec::default();
        s.rooms = (0..n)
            .map(|i| Room {
                id: i.to_string(),
                cell: [i as i32, 0],
                style: Style::Either,
                pinned: i == 0,
            })
            .collect();
        s.links = (1..n)
            .map(|i| Link {
                a: (i - 1).to_string(),
                b: i.to_string(),
                gate: i == n - 1,
            })
            .collect();
        s.start = "0".into();
        s.exit = (n - 1).to_string();
        s.pickups = vec!["1".into()];
        s.protected = vec![s.exit.clone()];
        s.optional.clear();
        s.arrange = true;
        s
    }

    #[test]
    fn cutoff_and_infeasibility_are_distinct() {
        let mut s = path(8);
        s.budget = 0;
        assert_eq!(solve_request(&s).err().unwrap().status, Status::Unknown);
        s.budget = 4;
        assert_eq!(solve_request(&s).err().unwrap().status, Status::Unknown);
        s.budget = 200;
        assert!(solve_request(&s).is_ok());
        s.rooms[7].pinned = true;
        s.rooms[7].cell = [6, 0];
        assert_eq!(solve_request(&s).err().unwrap().status, Status::Impossible);
        assert_eq!(
            solve(canonical(&s).unwrap(), None, &AtomicBool::new(true))
                .err()
                .unwrap()
                .status,
            Status::Unknown
        );
    }

    #[test]
    fn approved_shortcut_can_improve_a_checked_incumbent() {
        let mut s = path(6);
        s.arrange = false;
        for (r, at) in s
            .rooms
            .iter_mut()
            .zip([[0, 0], [1, 0], [2, 0], [2, 1], [1, 1], [0, 1]])
        {
            r.cell = at;
        }
        let shortcut = Link {
            a: "1".into(),
            b: "4".into(),
            gate: false,
        };
        let bypass = Link {
            a: "0".into(),
            b: "5".into(),
            gate: false,
        };
        s.intent.as_mut().unwrap().shortcuts = vec![shortcut.clone(), bypass.clone()];
        s.budget = 1;
        let incumbent = solve_request(&s).unwrap();
        assert!(!incumbent.optimal);
        assert_eq!(incumbent.resolved.links.len(), 5);
        s.budget = 4;
        let solution = solve_request(&s).unwrap();
        assert!(solution.optimal);
        assert!(solution.resolved.links.contains(&shortcut));
        assert!(!solution.resolved.links.contains(&bypass));
        s.intent.as_mut().unwrap().prefer_short = 0;
        assert_eq!(solve_request(&s).unwrap().resolved.links.len(), 5);
        s.intent.as_mut().unwrap().max_steps = 3;
        assert_eq!(solve_request(&s).unwrap().resolved.links.len(), 6);
        s.intent.as_mut().unwrap().max_steps = 2;
        assert_eq!(solve_request(&s).err().unwrap().status, Status::Impossible);
    }

    #[test]
    fn pinned_paths_and_loops_are_stable_in_two_kits() {
        let mut diversity = BTreeSet::new();
        for style in [Style::Garden, Style::Stone] {
            for seed in 0..200 {
                let mut s = path(8 + seed as usize % 17);
                s.seed = seed;
                s.intent.as_mut().unwrap().prefer = style;
                // A four-room loop at the start, then a chain to the gate.
                s.links.push(Link {
                    a: "0".into(),
                    b: "3".into(),
                    gate: false,
                });
                let a = solve_request(&s).unwrap();
                assert!(a.optimal);
                assert!(a.resolved.rooms.iter().all(|r| r.style == style));
                assert_eq!(a.resolved.rooms[0].cell, [0, 0]);
                check_cells(&a.resolved).unwrap();
                canonical(&a.resolved).unwrap();
                diversity.insert(a.resolved.rooms.iter().map(|r| r.cell).collect::<Vec<_>>());
                s.rooms.reverse();
                s.links.reverse();
                for l in &mut s.links {
                    std::mem::swap(&mut l.a, &mut l.b);
                }
                let b = solve_request(&s).unwrap();
                assert_eq!(a.decisions, b.decisions);
                assert_eq!(a.resolved, b.resolved);
            }
        }
        assert!(diversity.len() > 150);
        for seed in 0..40 {
            let mut s = path(8 + seed as usize % 17);
            s.seed = seed;
            s.links.push(Link {
                a: "0".into(),
                b: "2".into(),
                gate: false,
            });
            assert_eq!(solve_request(&s).err().unwrap().status, Status::Impossible);
        }
    }

    #[test]
    fn embedding_matches_free_walk_enumeration() {
        let mut spec = path(5);
        spec.required = 0;
        spec.protected.clear();
        spec.pickups.clear();
        spec.links.clear();
        let pairs: Vec<_> = (0..5)
            .flat_map(|i| (i + 1..5).map(move |j| (i, j)))
            .collect();
        // Every connected graph has a spanning tree. Enumerate every labelled
        // five-cell polyomino by extending at any occupied neighbor.
        fn extend(points: &mut Vec<Cell>, masks: &mut BTreeSet<usize>, pairs: &[(usize, usize)]) {
            if points.len() == 5 {
                let mut mask = 0;
                for (bit, &(i, j)) in pairs.iter().enumerate() {
                    if distance(points[i], points[j]) == 1 {
                        mask |= 1 << bit;
                    }
                }
                masks.insert(mask);
                return;
            }
            for i in 0..points.len() {
                let [x, y] = points[i];
                for c in [[x - 1, y], [x + 1, y], [x, y + 1], [x, y - 1]] {
                    if points.contains(&c) {
                        continue;
                    }
                    for j in 1..=points.len() {
                        points.insert(j, c);
                        extend(points, masks, pairs);
                        points.remove(j);
                    }
                }
            }
        }
        let mut masks = BTreeSet::new();
        extend(&mut vec![[0, 0]], &mut masks, &pairs);
        let mut count = 0;
        for mask in 0..1024usize {
            spec.links = pairs
                .iter()
                .enumerate()
                .filter(|(bit, _)| mask & (1 << bit) != 0)
                .map(|(_, (i, j))| Link {
                    a: i.to_string(),
                    b: j.to_string(),
                    gate: false,
                })
                .collect();
            if progress::check(&spec, &spec.links).is_err() {
                continue;
            }
            count += 1;
            let expected = masks.iter().any(|m| m & mask == mask);
            let result = solve_request(&spec);
            assert_eq!(result.is_ok(), expected, "mask {mask}");
            if let Err(e) = result {
                assert_eq!(e.status, Status::Impossible);
            }
        }
        assert_eq!(count, 728);
    }
}
