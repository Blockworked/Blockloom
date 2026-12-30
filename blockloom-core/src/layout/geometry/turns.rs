//! Check the actual mesh polyline when the navigator cuts across a corner.

use super::*;

// Allow a quarter pixel beyond the controller and its skin for roundoff.
const CLEARANCE: f32 = 18.25;

impl Rect {
    fn on_turn(self, a: Vec2, b: Vec2) -> bool {
        if !self.touches(a, b, CLEARANCE) {
            return false;
        }
        if a.x == b.x
            || a.y == b.y
            || self.touches(a, a, CLEARANCE)
            || self.touches(b, b, CLEARANCE)
        {
            return true;
        }
        let line = (b - a).as_dvec2();
        let mut left = false;
        let mut right = false;
        // Disjoint segments are closest at an end of the path or a corner of the box.
        for x in [self.lo.x, self.hi.x] {
            for y in [self.lo.y, self.hi.y] {
                let corner = Vec2::new(x, y).as_dvec2() - a.as_dvec2();
                let t = (line.dot(corner) / line.length_squared()).clamp(0., 1.);
                if (corner - line * t).length_squared() <= f64::from(CLEARANCE).powi(2) {
                    return true;
                }
                let side = line.perp_dot(corner);
                left |= side <= 0.;
                right |= side >= 0.;
            }
        }
        // Test all separating axes for a line crossing the interior.
        left && right && self.touches(a, b, 0.)
    }
}

pub(super) fn check(
    mesh: &polyanya::Mesh,
    settings: &nav::NavSettings,
    links: &[Link],
    centers: &Centers<'_>,
    open: bool,
    solids: &BTreeMap<String, [i32; 4]>,
) -> Result<usize, Issue> {
    let mut neighbors = BTreeMap::<&str, Vec<&str>>::new();
    for link in links.iter().filter(|l| !l.gate || open) {
        neighbors.entry(&link.a).or_default().push(&link.b);
        neighbors.entry(&link.b).or_default().push(&link.a);
    }
    let mut turns = BTreeSet::new();
    for adjacent in neighbors.values() {
        for &a in adjacent {
            for &b in adjacent {
                let offset = centers[a] - centers[b];
                if offset.x != 0. && offset.y != 0. {
                    turns.insert((a, b));
                }
            }
        }
    }
    let bodies: Vec<_> = solids
        .iter()
        .filter(|(name, _)| !open || !name.starts_with("gate/"))
        .map(|(key, bounds)| {
            let [x, y, u, v] = bounds.map(|n| n as f32);
            (
                key,
                Rect {
                    lo: Vec2::new(x, y),
                    hi: Vec2::new(u, v),
                },
            )
        })
        .collect();
    for &(a, b) in &turns {
        let mut from = centers[a];
        let end = centers[b].to_array();
        let route = nav::find_route(mesh, from.into(), end, settings, 1)
            .filter(|path| path.last() == Some(&end))
            .ok_or_else(|| {
                Issue::unknown(
                    a,
                    format!("No mesh route around the turn to {b}: clear the adjoining openings"),
                )
            })?;
        for point in route {
            let to = Vec2::from(point);
            if !to.is_finite() {
                return Err(Issue::unknown(
                    a,
                    "Invalid turn geometry: rebuild the navigation mesh",
                ));
            }
            if let Some((key, _)) = bodies.iter().find(|(_, rect)| rect.on_turn(from, to)) {
                return Err(Issue::unknown(
                    format!("{a} to {b}"),
                    format!(
                        "The turn passes too close to {key}: restore the wall and walker clearance"
                    ),
                ));
            }
            from = to;
        }
    }
    Ok(turns.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_catches_faces_corners_and_the_interior_but_allows_an_oblique_miss() {
        let wall = Rect {
            lo: Vec2::ZERO,
            hi: Vec2::splat(100.),
        };
        for (a, b, hit) in [
            ([-50., 50.], [150., 80.], true),
            ([-50., -54.], [145., -18.], false),
            ([-50., 25.], [25., -50.], true),
            ([-50., 22.], [22., -50.], false),
            ([-55., 52.], [-18., 53.], true),
            ([120., 100.], [120., 100.], false),
            ([118.25, 100.], [118.25, 100.], true),
        ] {
            assert_eq!(wall.on_turn(a.into(), b.into()), hit, "{a:?} to {b:?}");
            assert_eq!(wall.on_turn(b.into(), a.into()), hit, "{b:?} to {a:?}");
        }
    }
}
