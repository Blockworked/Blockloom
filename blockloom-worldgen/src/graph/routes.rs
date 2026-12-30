//! Ways laid over finished land: a road or a path between places a graph
//! names, found on whatever ground a seed gave. The graph says where it
//! must go and how steep it may be; the way round a hill is worked out here,
//! the same every time for the same ground.

use super::{num, structures::MAX_COORD};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

const MAX_ROUTES: usize = 16;
const MAX_POINTS: usize = 32;
/// Metres between the places a way is chosen from.
const PACE: f64 = 4.0;
/// Metres between the points a way is written down as.
const SPACED: f64 = 14.0;
/// How far an end may move to find a footing.
const NUDGE: f64 = 48.0;
/// How much further around is worth a metre over water.
const BRIDGE: f64 = 5.0;
/// How far over water a way passes.
const CLEAR: f64 = 1.4;
const MAX_OPENED: usize = 400_000;

/// A way a graph asks for.
#[derive(Debug, Clone, PartialEq)]
pub struct Route {
    /// Keeps it the same way when others are added around it.
    pub id: String,
    /// What kind of way the world should make of it.
    pub kind: String,
    /// The places it goes through, in order.
    pub through: Vec<[f64; 2]>,
    /// The most it climbs over one.
    pub steep: f64,
}

/// What the ground is like somewhere.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Footing {
    pub height: f64,
    /// Where the water over it reaches, if any lies there.
    pub water: Option<f64>,
    /// Something already stands there.
    pub taken: bool,
}

/// A route on one piece of land.
#[derive(Debug, Clone, PartialEq)]
pub struct Way {
    /// Points to run a curve through, with its heights.
    pub points: Vec<[f64; 3]>,
    /// The ground it covers, corner by corner.
    pub line: Vec<[f64; 2]>,
    pub length: f64,
    /// How much of its length crosses water.
    pub over_water: f64,
    /// How far its ends and turns moved to find a footing.
    pub moved: f64,
}

pub(super) fn parse(list: &Value) -> Result<Vec<Route>, String> {
    let list = list
        .as_array()
        .filter(|l| l.len() <= MAX_ROUTES)
        .ok_or(format!("routes lists up to {MAX_ROUTES} ways"))?;
    let mut out: Vec<Route> = Vec::new();
    for (n, v) in list.iter().enumerate() {
        let id = v["id"]
            .as_str()
            .map_or_else(|| (n + 1).to_string(), str::to_string);
        let at = |e: String| format!("route {id}: {e}");
        if out.iter().any(|r| r.id == id) {
            return Err(format!("two routes have the id {id}: give each its own"));
        }
        let through = v["through"]
            .as_array()
            .filter(|p| (2..=MAX_POINTS).contains(&p.len()))
            .ok_or_else(|| at(format!("it goes through 2 to {MAX_POINTS} places")))?
            .iter()
            .map(|p| {
                let read = |k: usize| {
                    p.get(k)
                        .and_then(Value::as_f64)
                        .filter(|v| v.abs() <= MAX_COORD as f64)
                };
                match (read(0), read(1), p.get(2)) {
                    (Some(x), Some(z), None) => Ok([x, z]),
                    _ => Err(at("a place is [x, z]".into())),
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let steep = num(v, "steep", 0.12).map_err(at)?;
        if !(0.01..=1.0).contains(&steep) {
            return Err(at(
                "steep is 0.01 to 1, how far it may climb over one".into()
            ));
        }
        out.push(Route {
            kind: v["kind"].as_str().unwrap_or("Road").to_string(),
            id: id.clone(),
            through,
            steep,
        });
    }
    Ok(out)
}

/// Neighbours of a place on the lattice, near and a knight's move away.
const MOVES: [[i32; 2]; 16] = [
    [1, 0],
    [-1, 0],
    [0, 1],
    [0, -1],
    [1, 1],
    [1, -1],
    [-1, 1],
    [-1, -1],
    [2, 1],
    [2, -1],
    [-2, 1],
    [-2, -1],
    [1, 2],
    [1, -2],
    [-1, 2],
    [-1, -2],
];

struct Lattice<'a> {
    from: [f64; 2],
    size: [i32; 2],
    ground: &'a dyn Fn(f64, f64) -> Option<Footing>,
    known: HashMap<[i32; 2], Option<Footing>>,
}

impl Lattice<'_> {
    fn place(&self, c: [i32; 2]) -> [f64; 2] {
        [0, 1].map(|a| self.from[a] + f64::from(c[a]) * PACE)
    }

    fn footing(&mut self, c: [i32; 2]) -> Option<Footing> {
        if (0..2).any(|a| c[a] < 0 || c[a] > self.size[a]) {
            return None;
        }
        let [x, z] = self.place(c);
        let ground = self.ground;
        *self.known.entry(c).or_insert_with(|| ground(x, z))
    }

    /// The nearest dry, open place to a point, and how far away it is.
    fn nearest(&mut self, p: [f64; 2]) -> Option<([i32; 2], f64)> {
        let mid = [0, 1].map(|a| ((p[a] - self.from[a]) / PACE).round() as i32);
        let far = (NUDGE / PACE) as i32;
        let mut best: Option<([i32; 2], f64)> = None;
        for dz in -far..=far {
            for dx in -far..=far {
                let c = [mid[0] + dx, mid[1] + dz];
                let [x, z] = self.place(c);
                let off = (x - p[0]).hypot(z - p[1]);
                if off > NUDGE || best.is_some_and(|(_, b)| b <= off) {
                    continue;
                }
                if self
                    .footing(c)
                    .is_some_and(|f| f.water.is_none() && !f.taken)
                {
                    best = Some((c, off));
                }
            }
        }
        best
    }

    /// The cheapest places from `a` to `b`, both included.
    fn search(&mut self, a: [i32; 2], b: [i32; 2], steep: f64) -> Option<Vec<[i32; 2]>> {
        let guess = |c: [i32; 2]| f64::from(c[0] - b[0]).hypot(f64::from(c[1] - b[1])) * PACE;
        // Costs are kept in millimetres, so two machines order them alike.
        let whole = |v: f64| (v * 1000.0).round() as u64;
        let mut cost: HashMap<[i32; 2], (u64, [i32; 2])> = HashMap::from([(a, (0, a))]);
        let mut open = BinaryHeap::from([Reverse((whole(guess(a)), a))]);
        let mut done: HashMap<[i32; 2], ()> = HashMap::new();
        while let Some(Reverse((_, c))) = open.pop() {
            if done.insert(c, ()).is_some() {
                continue;
            }
            if c == b {
                let mut path = vec![b];
                while path[path.len() - 1] != a {
                    path.push(cost[&path[path.len() - 1]].1);
                }
                path.reverse();
                return Some(path);
            }
            if done.len() > MAX_OPENED {
                return None;
            }
            let (spent, _) = cost[&c];
            let here = self.footing(c)?;
            for m in MOVES {
                let next = [c[0] + m[0], c[1] + m[1]];
                if done.contains_key(&next) {
                    continue;
                }
                let Some(there) = self.footing(next).filter(|f| !f.taken) else {
                    continue;
                };
                let far = f64::from(m[0]).hypot(f64::from(m[1])) * PACE;
                let stand = |f: &Footing| f.water.map_or(f.height, |w| w + CLEAR);
                let climb = (stand(&there) - stand(&here)).abs() / far / steep;
                let wet = there.water.is_some() || here.water.is_some();
                let step = far
                    * (1.0 + climb * climb + 8.0 * (climb - 1.0).max(0.0))
                    * if wet { BRIDGE } else { 1.0 };
                let sum = spent + whole(step);
                if cost.get(&next).is_none_or(|(s, _)| sum < *s) {
                    cost.insert(next, (sum, c));
                    open.push(Reverse((sum + whole(guess(next)), next)));
                }
            }
        }
        None
    }
}

impl Route {
    /// Finds this way over `ground` inside `area`, lowest corner first.
    pub fn solve(
        &self,
        area: [[f64; 2]; 2],
        ground: &dyn Fn(f64, f64) -> Option<Footing>,
    ) -> Result<Way, String> {
        let mut lattice = Lattice {
            from: area[0],
            size: [0, 1].map(|a| ((area[1][a] - area[0][a]) / PACE).floor() as i32),
            ground,
            known: HashMap::new(),
        };
        let mut moved: f64 = 0.0;
        let mut stops = Vec::new();
        for p in &self.through {
            let (c, off) = lattice.nearest(*p).ok_or_else(|| {
                format!(
                    "route {}: no dry ground near {:.0}, {:.0}: move that place",
                    self.id, p[0], p[1]
                )
            })?;
            moved = moved.max(off);
            stops.push(c);
        }
        stops.dedup();
        let mut path: Vec<[i32; 2]> = Vec::new();
        for leg in stops.windows(2) {
            let found = lattice
                .search(leg[0], leg[1], self.steep)
                .ok_or_else(|| format!("route {}: there is no way through", self.id))?;
            path.extend(found.into_iter().skip(usize::from(!path.is_empty())));
        }
        if path.len() < 2 {
            return Err(format!("route {}: its places are one place", self.id));
        }
        // Easing a corner never takes it onto what the way went round.
        let line = eased(path.iter().map(|c| lattice.place(*c)).collect(), &|p| {
            ground(p[0], p[1]).is_some_and(|f| !f.taken)
        });
        self.write(&line, moved, ground)
    }

    /// Puts heights along a line, none steeper than the route allows.
    fn write(
        &self,
        line: &[[f64; 2]],
        moved: f64,
        ground: &dyn Fn(f64, f64) -> Option<Footing>,
    ) -> Result<Way, String> {
        let mut along = vec![0.0];
        for w in line.windows(2) {
            along.push(along[along.len() - 1] + (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]));
        }
        let length = along[along.len() - 1];
        let mut last = 0.0;
        let feet: Vec<Footing> = line
            .iter()
            .map(|p| {
                let f = ground(p[0], p[1]).unwrap_or(Footing {
                    height: last,
                    water: None,
                    taken: false,
                });
                last = f.height;
                f
            })
            .collect();
        // Halfway between the lowest line over the ground and the highest
        // one under it: each is as steep as asked at most, so this is too.
        let reach = |at: f64, of: &dyn Fn(&Footing) -> Option<f64>, up: bool| {
            let sign = if up { 1.0 } else { -1.0 };
            feet.iter()
                .zip(&along)
                .filter_map(|(f, s)| Some(sign * of(f)? - self.steep * (at - s).abs()))
                .fold(f64::NEG_INFINITY, f64::max)
                * sign
        };
        let land = |f: &Footing| Some(f.water.map_or(f.height, |w| w + CLEAR));
        let water = |f: &Footing| f.water.map(|w| w + CLEAR);
        let height = |at: f64| {
            let middle = (reach(at, &land, true) + reach(at, &land, false)) / 2.0;
            middle.max(reach(at, &water, true))
        };
        let count = (length / SPACED).round().max(1.0) as usize;
        let mut points = Vec::with_capacity(count + 1);
        let mut k = 0;
        for n in 0..=count {
            let at = length * n as f64 / count as f64;
            while k + 2 < along.len() && along[k + 1] < at {
                k += 1;
            }
            let t = ((at - along[k]) / (along[k + 1] - along[k]).max(1e-9)).clamp(0.0, 1.0);
            let flat = [0, 1].map(|a| line[k][a] + (line[k + 1][a] - line[k][a]) * t);
            points.push([flat[0], height(at), flat[1]]);
        }
        let over_water = along
            .windows(2)
            .zip(&feet)
            .filter(|(_, f)| f.water.is_some())
            .map(|(w, _)| w[1] - w[0])
            .sum();
        Ok(Way {
            points,
            line: line.to_vec(),
            length,
            over_water,
            moved,
        })
    }
}

/// A line without the corners its lattice gave it. Its ends stay put.
fn eased(mut line: Vec<[f64; 2]>, open: &dyn Fn([f64; 2]) -> bool) -> Vec<[f64; 2]> {
    for _ in 0..12 {
        let before = line.clone();
        for k in 1..line.len() - 1 {
            let to =
                [0, 1].map(|a| (before[k - 1][a] + 2.0 * before[k][a] + before[k + 1][a]) / 4.0);
            if open(to) {
                line[k] = to;
            }
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn road(through: &[[f64; 2]], steep: f64) -> Route {
        parse(&json!([{"id": "r", "through": through, "steep": steep}]))
            .unwrap()
            .remove(0)
    }

    fn dry(height: f64) -> Option<Footing> {
        Some(Footing {
            height,
            water: None,
            taken: false,
        })
    }

    const AREA: [[f64; 2]; 2] = [[-100.0, -100.0], [100.0, 100.0]];

    fn steepest(way: &Way) -> f64 {
        way.points
            .windows(2)
            .map(|w| (w[1][1] - w[0][1]).abs() / (w[1][0] - w[0][0]).hypot(w[1][2] - w[0][2]))
            .fold(0.0, f64::max)
    }

    #[test]
    fn it_goes_round_a_hill_and_keeps_to_its_slope() {
        let hill = |x: f64, z: f64| dry(60.0 * (-(x * x + (z - 8.0).powi(2)) / 900.0).exp());
        let route = road(&[[-90.0, 0.0], [90.0, 0.0]], 0.1);
        let way = route.solve(AREA, &hill).unwrap();
        assert!(way.length > 185.0, "{}", way.length);
        assert!(
            way.points.iter().any(|p| p[2] < -30.0),
            "it leaves the straight line"
        );
        assert!(steepest(&way) <= 0.11, "{}", steepest(&way));
        assert_eq!(way, route.solve(AREA, &hill).unwrap());
    }

    #[test]
    fn it_crosses_water_where_that_is_short_and_stays_over_it() {
        // A river along z with a narrow place at z = 60.
        let ground = |x: f64, z: f64| {
            let half = if (z - 60.0).abs() < 12.0 { 5.0 } else { 30.0 };
            Some(Footing {
                height: if x.abs() < half { -4.0 } else { 2.0 },
                water: (x.abs() < half).then_some(0.0),
                taken: false,
            })
        };
        let way = road(&[[-90.0, 0.0], [90.0, 0.0]], 0.2)
            .solve(AREA, &ground)
            .unwrap();
        assert!(
            way.over_water > 4.0 && way.over_water < 25.0,
            "{}",
            way.over_water
        );
        for p in way.points.iter().filter(|p| p[0].abs() < 4.0) {
            assert!((p[2] - 60.0).abs() < 16.0 && p[1] >= 1.2, "{p:?}");
        }
    }

    #[test]
    fn what_stands_in_the_way_is_walked_round_and_a_sealed_place_is_refused() {
        let wall = |gap: f64| {
            move |x: f64, z: f64| {
                Some(Footing {
                    height: 0.0,
                    water: None,
                    taken: x.abs() < 10.0 && z < gap,
                })
            }
        };
        let route = road(&[[-90.0, 0.0], [90.0, 0.0]], 0.2);
        let way = route.solve(AREA, &wall(50.0)).unwrap();
        let through: Vec<f64> = way
            .points
            .iter()
            .filter(|p| p[0].abs() < 8.0)
            .map(|p| p[2])
            .collect();
        assert!(through.iter().all(|z| *z > 48.0), "{through:?}");
        let why = route.solve(AREA, &wall(500.0)).unwrap_err();
        assert!(why.contains("no way through"), "{why}");
        let sea = |_: f64, _: f64| {
            Some(Footing {
                height: 0.0,
                water: Some(5.0),
                taken: false,
            })
        };
        assert!(
            route
                .solve(AREA, &sea)
                .unwrap_err()
                .contains("no dry ground")
        );
    }

    #[test]
    fn a_route_says_what_is_wrong_with_it() {
        for (v, part) in [
            (json!([{"through": [[0, 0]]}]), "2 to 32 places"),
            (json!([{"through": [[0, 0], [1, 2, 3]]}]), "[x, z]"),
            (json!([{"through": [[0, 0], [9, 9]], "steep": 4}]), "steep"),
            (
                json!([{"id": "a", "through": [[0, 0], [9, 9]]}, {"id": "a", "through": [[0, 0], [9, 9]]}]),
                "two routes",
            ),
            (json!({}), "lists up to"),
        ] {
            let why = parse(&v).unwrap_err();
            assert!(why.contains(part), "{why}");
        }
    }
}
