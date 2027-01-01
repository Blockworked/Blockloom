//! Working out what a walk does before anyone walks it.

use super::Geometry;
use super::kernel::{Way, wrap};

/// What a walk along straight legs comes to.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Forecast {
    /// Metres.
    pub length: f64,
    /// Degrees anything carried along turns, counterclockwise from above.
    pub turned: f64,
    /// Where a needle that started at `start` points afterwards, 0 to 360.
    pub bearing: f64,
    /// Whether the walk ends where it began.
    pub closed: bool,
    /// Square metres it goes round, where it is closed: the turn is this
    /// times the curvature.
    pub area: Option<f64>,
    /// The legs as they lie on the map, each a line of `[x, z]`.
    pub lines: Vec<Vec<[f64; 2]>>,
}

/// Follows `stops` (`[x, z]` on the map) one after the other, going straight.
/// Says no where two stops are opposite each other on a ball, since nobody
/// can say which way that leg goes.
pub fn forecast(geometry: &Geometry, stops: &[[f64; 2]], start: f64) -> Result<Forecast, String> {
    if !geometry.is_on() {
        return Err("This scene is flat in the ordinary way: set Geometry to Flat, Spherical or Hyperbolic first".into());
    }
    if stops.len() < 2 {
        return Err(
            "A walk needs at least two stops: name where it starts and where it goes".into(),
        );
    }
    let space = geometry.space();
    let edge = f64::from(geometry.edge);
    let mut out = Forecast {
        length: 0.0,
        turned: 0.0,
        bearing: 0.0,
        closed: false,
        area: None,
        lines: Vec::new(),
    };
    for (i, stop) in stops.iter().enumerate() {
        if !stop.iter().all(|v| v.is_finite()) || stop[0].hypot(stop[1]) > edge {
            return Err(format!(
                "Stop {} is past the edge of the ground: keep it within {edge} m of the middle",
                i + 1
            ));
        }
    }
    let mut turned = 0.0;
    for (i, leg) in stops.windows(2).enumerate() {
        let (from, to) = (space.point(leg[0]), space.point(leg[1]));
        let log = space.log(from, to);
        if log.way == Way::Every {
            return Err(format!(
                "Stops {} and {} are opposite each other, so every way between them is as short: add a stop between them",
                i + 1,
                i + 2
            ));
        }
        out.length += log.distance;
        turned += space.turn(from, to);
        // Short enough pieces that the line looks bent where it is.
        let pieces = (log.distance / 0.5).ceil().clamp(1.0, 256.0) as usize;
        out.lines.push(
            (0..=pieces)
                .map(|n| {
                    let share = n as f64 / pieces as f64;
                    let along = [log.along[0] * share, log.along[1] * share];
                    space.chart(space.step(from, along))
                })
                .collect(),
        );
    }
    let ends = |p: [f64; 2]| space.point(p);
    out.closed = space.distance(ends(stops[0]), ends(stops[stops.len() - 1])) < 1e-3;
    out.turned = turned.to_degrees();
    out.bearing = wrap(start.to_radians() + turned)
        .to_degrees()
        .rem_euclid(360.0);
    if out.closed && !space.is_flat() {
        out.area = Some((turned / space.curvature()).abs());
    }
    Ok(out)
}
