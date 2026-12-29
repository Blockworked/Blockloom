//! Fills an outline with holes in it with triangles, for a corridor's ends.

use crate::profile::{Line, holds};

type P = [f64; 2];

fn cross(o: P, a: P, b: P) -> f64 {
    (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
}

/// Triangles over an outline and its holes, as `(line, point)` corners. The
/// outline goes clockwise and holes the other way, as [`Line`]s do; triangles
/// come out clockwise. `None` when it can't be filled.
pub(crate) fn fill(lines: &[Line], outline: usize, width: f64) -> Option<Vec<[(usize, usize); 3]>> {
    let at = |v: (usize, usize)| lines[v.0].point(v.1, width);
    let around: Vec<P> = (0..lines[outline].points.len())
        .map(|i| at((outline, i)))
        .collect();
    let mut holes: Vec<usize> = (0..lines.len())
        .filter(|&h| {
            lines[h].inside
                && lines[h].caps
                && (0..lines[h].points.len()).all(|i| holds(&around, at((h, i))))
        })
        .collect();
    let mut loop_: Vec<(usize, usize)> = (0..around.len()).map(|i| (outline, i)).collect();
    // Cut to each hole from the outline, the one farthest right first.
    let right = |h: usize| {
        (0..lines[h].points.len())
            .max_by(|a, b| at((h, *a))[0].total_cmp(&at((h, *b))[0]))
            .unwrap_or(0)
    };
    holes.sort_by(|a, b| at((*b, right(*b)))[0].total_cmp(&at((*a, right(*a)))[0]));
    for hole in holes {
        let from = right(hole);
        let p = at((hole, from));
        let bridge = (0..loop_.len())
            .filter(|&i| sees(&loop_, &at, i, p) && clear_of(lines, hole, &at, p, at(loop_[i])))
            .min_by(|a, b| {
                let far = |i: usize| {
                    let q = at(loop_[i]);
                    (q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)
                };
                far(*a).total_cmp(&far(*b))
            })?;
        let n = lines[hole].points.len();
        let mut with = loop_[..=bridge].to_vec();
        with.extend((0..=n).map(|k| (hole, (from + k) % n)));
        with.extend_from_slice(&loop_[bridge..]);
        loop_ = with;
    }
    let mut out = Vec::new();
    while loop_.len() > 3 {
        let n = loop_.len();
        let ear = (0..n).find(|&i| {
            let (a, b, c) = (
                at(loop_[(i + n - 1) % n]),
                at(loop_[i]),
                at(loop_[(i + 1) % n]),
            );
            // Clockwise all the way round: an ear turns right.
            cross(a, b, c) < -1e-12
                && loop_.iter().all(|v| {
                    let p = at(*v);
                    p == a
                        || p == b
                        || p == c
                        || !(cross(a, b, p) <= 0.0
                            && cross(b, c, p) <= 0.0
                            && cross(c, a, p) <= 0.0)
                })
        });
        let i = match ear {
            Some(i) => i,
            // A point on a straight edge adds nothing: drop it.
            None => (0..n).find(|&i| {
                cross(
                    at(loop_[(i + n - 1) % n]),
                    at(loop_[i]),
                    at(loop_[(i + 1) % n]),
                )
                .abs()
                    <= 1e-12
            })?,
        };
        if ear.is_some() {
            out.push([loop_[(i + n - 1) % n], loop_[i], loop_[(i + 1) % n]]);
        }
        loop_.remove(i);
    }
    out.push([loop_[0], loop_[1], loop_[2]]);
    Some(out)
}

fn meets(a: P, b: P, c: P, d: P) -> bool {
    let (p, q) = (cross(a, b, c), cross(a, b, d));
    let (r, s) = (cross(c, d, a), cross(c, d, b));
    (p > 0.0) != (q > 0.0) && (r > 0.0) != (s > 0.0)
}

/// Whether the outline's corner `i` can be joined to `p` without crossing it.
fn sees(loop_: &[(usize, usize)], at: &impl Fn((usize, usize)) -> P, i: usize, p: P) -> bool {
    let q = at(loop_[i]);
    let n = loop_.len();
    (0..n).all(|e| {
        let (a, b) = (at(loop_[e]), at(loop_[(e + 1) % n]));
        a == q || b == q || !meets(a, b, p, q)
    })
}

fn clear_of(lines: &[Line], hole: usize, at: &impl Fn((usize, usize)) -> P, p: P, q: P) -> bool {
    lines.iter().enumerate().all(|(h, line)| {
        if !(line.inside && line.caps) {
            return true;
        }
        let n = line.points.len();
        (0..n).all(|e| {
            let (a, b) = (at((h, e)), at((h, (e + 1) % n)));
            (h == hole && (a == p || b == p)) || a == q || b == q || !meets(a, b, p, q)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::{Preset, Profile, Strip, area, ring};

    fn filled(profile: &Profile) -> f64 {
        let lines = profile.lines().unwrap();
        let mut total = 0.0;
        for (i, line) in lines.iter().enumerate() {
            if line.closed && line.caps && !line.inside {
                for t in fill(&lines, i, 1.0).unwrap() {
                    let one = area(&t.map(|v| lines[v.0].point(v.1, 1.0)));
                    assert!(one <= 0.0, "a triangle faces the wrong way");
                    total -= one;
                }
            }
        }
        total
    }

    fn drawn(points: &[[f32; 2]]) -> f64 {
        let points: Vec<P> = points.iter().map(|p| [p[0] as f64, p[1] as f64]).collect();
        area(&points).abs()
    }

    #[test]
    fn a_pipes_end_is_a_ring_and_not_a_disc() {
        let pipe = Preset::Pipe.profile();
        let wanted = drawn(&pipe.strips[0].points) - drawn(&pipe.strips[1].points);
        assert!((filled(&pipe) - wanted).abs() < 1e-6);
    }

    #[test]
    fn hollows_and_several_holes_fill_exactly() {
        let road = Preset::Road.profile();
        assert!((filled(&road) - drawn(&road.strips[0].points)).abs() < 1e-6);
        let hole = |x: f32| Strip {
            closed: true,
            inside: true,
            points: ring(0.5, 9)
                .iter()
                .map(|p| [p[0] + x, p[1] + 0.1 * x])
                .collect(),
            ..Strip::default()
        };
        let mut block = Profile {
            strips: vec![
                Strip {
                    closed: true,
                    points: vec![
                        [-4.0, -2.0],
                        [4.0, -2.0],
                        [4.0, 2.0],
                        [0.0, 1.2],
                        [-4.0, 2.0],
                    ],
                    ..Strip::default()
                },
                hole(-2.5),
                hole(0.0),
                hole(2.5),
            ],
            ..Profile::default()
        };
        block.lanes.clear();
        let wanted = drawn(&block.strips[0].points)
            - block.strips[1..]
                .iter()
                .map(|s| drawn(&s.points))
                .sum::<f64>();
        assert!((filled(&block) - wanted).abs() < 1e-6);
    }
}
