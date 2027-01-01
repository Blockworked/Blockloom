//! Exact minimum sign for a whole-centimetre segment against a rounded box.
use super::{Sweep, Time};
use glam::DVec4;
use std::cmp::Ordering;

pub(super) fn rounded(p: DVec4, d: DVec4, half: DVec4, radius: f64) -> Sweep {
    let [p, d, h] = [p, d, half].map(|v| v.to_array().map(|x| x as i64));
    let mut cuts = vec![Time(0, 1), Time(1, 1)];
    for i in 0..4 {
        for face in [-h[i], h[i]] {
            let t = Time((face - p[i]) * d[i].signum(), d[i].abs());
            if t.0 > 0 && t.0 < t.1 {
                cuts.push(t);
            }
        }
    }
    cuts.sort_by(|t, u| (t.0 * u.1).cmp(&(u.0 * t.1)));
    let mut result = Sweep::Clear;
    for ends in cuts.windows(2) {
        let (lo, hi) = (ends[0], ends[1]);
        if !lo.before(hi) {
            continue;
        }
        // The mediant is strictly inside this piece. Keep only active faces.
        let (a, b) = (lo.0 + hi.0, lo.1 + hi.1);
        let (mut speed, mut linear, mut constant) = (0_i128, 0_i128, -(radius as i128).pow(2));
        for i in 0..4 {
            let pos = p[i] * b + d[i] * a;
            if pos.abs() <= h[i] * b {
                continue;
            }
            let q = i128::from(p[i] - pos.signum() * h[i]);
            let v = i128::from(d[i]);
            speed += v * v;
            linear += q * v;
            constant += q * q;
        }
        // At the stationary point compare AC-B^2. Otherwise evaluate
        // the nearer endpoint. Products stay below 2^88 in this domain.
        let slope = |t: Time| speed * i128::from(t.0) + linear * i128::from(t.1);
        let at = |Time(n, m): Time| {
            let (n, m) = (i128::from(n), i128::from(m));
            speed * n * n + 2 * linear * n * m + constant * m * m
        };
        let sign = if slope(lo) >= 0 {
            at(lo)
        } else if slope(hi) <= 0 {
            at(hi)
        } else {
            speed * constant - linear * linear
        };
        match sign.cmp(&0) {
            Ordering::Less => return Sweep::Interior,
            Ordering::Equal => result = Sweep::Touch,
            Ordering::Greater => {}
        }
    }
    result
}
