//! Places a project fixes on generated Highlands land: flat pads, paths,
//! a river, ridges and areas kept clear. One text line each, in blocks from
//! the middle of the map.
use super::{blend, field, num, pair_num, ramp};

/// What a `clear` line keeps out of its box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Keep {
    Rivers,
    Peaks,
    Caves,
    Trees,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Clear {
    keep: Keep,
    lo: (f32, f32),
    hi: (f32, f32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Pad {
    x: f32,
    z: f32,
    height: f32,
    radius: f32,
}

#[derive(Debug, Clone, PartialEq)]
struct Path {
    points: Vec<(f32, f32)>,
    height: f32,
    climb: Option<Climb>,
}
/// Ground rising along a direction, between two distances.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Climb {
    dx: f32,
    dz: f32,
    from: f32,
    to: f32,
    rise: f32,
}

/// Channel points with half widths, from the head to where the river joins
/// the generated network.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct River {
    pub points: Vec<(f32, f32, f32)>,
    pub join: (f32, f32),
    pub spring: Option<Spring>,
}
/// A pool above the head of a river, which spills into it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Spring {
    pub pool: (f32, f32, f32),
    pub bend: (f32, f32, f32),
    pub lift: u8,
}

/// Mountains along the line `x * a + z * b = at`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ridge {
    a: f32,
    b: f32,
    at: f32,
    width: f32,
    height: f32,
    wave: f32,
    start: Option<(f32, f32, f32, f32)>,
}

/// The parsed lines. `id` tells two sets apart in the terrain caches.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Landmarks {
    pub(super) id: u64,
    pads: Vec<Pad>,
    paths: Vec<Path>,
    /// Everything pads and paths can touch: low x and z, high x and z.
    reach: Option<[f32; 4]>,
    pub(super) rivers: Vec<River>,
    crossings: Vec<(f32, f32)>,
    clears: Vec<Clear>,
    ridges: Vec<Ridge>,
    /// Centre, inner and outer radius of the area only `ridges` shape.
    mountains: Option<(f32, f32, f32, f32)>,
}

const MAX_LINES: usize = 64;
// How far past a pad and a path's centre the ground eases back.
const PAD_EASE: f32 = 22.;
const PATH: (f32, f32) = (5., 26.);

impl Landmarks {
    pub(super) fn parse(lines: &[String]) -> Result<Self, String> {
        if lines.len() > MAX_LINES {
            return Err(format!("a world holds at most {MAX_LINES} landmarks"));
        }
        let mut marks = Self::default();
        for (n, line) in lines.iter().enumerate() {
            marks
                .add(line)
                .map_err(|why| format!("landmark {}: {why}", n + 1))?;
            for byte in line.bytes().chain(*b"\n") {
                marks.id = (marks.id ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3) ^ 0x9e37;
            }
        }
        if !marks.ridges.is_empty() && marks.mountains.is_none() {
            return Err("a ridge needs an area: add a `mountains` line".into());
        }
        let pads = marks.pads.iter().map(|p| (p.x, p.z, p.radius + PAD_EASE));
        let paths = marks.paths.iter().flat_map(|p| &p.points);
        for (x, z, r) in pads.chain(paths.map(|&(x, z)| (x, z, PATH.1))) {
            let [a, b, c, d] = marks.reach.unwrap_or([x, z, x, z]);
            marks.reach = Some([a.min(x - r), b.min(z - r), c.max(x + r), d.max(z + r)]);
        }
        Ok(marks)
    }

    fn add(&mut self, line: &str) -> Result<(), String> {
        let w: Vec<&str> = line.split_whitespace().collect();
        let mut i = 1;
        let place = |i: &mut usize| -> Result<(f32, f32), String> {
            let x = pair_num(&w, i, -8000., 8000.)?;
            Ok((x as f32, pair_num(&w, i, -8000., 8000.)? as f32))
        };
        let number = |i: usize| w.get(i).is_some_and(|v| v.parse::<f64>().is_ok());
        match w.first().copied() {
            Some("pad") => {
                let (x, z) = place(&mut i)?;
                let (mut height, mut radius) = (44., 12.);
                while i < w.len() {
                    match w[i] {
                        "height" => height = num(&w, &mut i, 12., 122.)? as f32,
                        "radius" => radius = num(&w, &mut i, 1., 256.)? as f32,
                        other => return Err(format!("unknown word {other}")),
                    }
                }
                self.pads.push(Pad {
                    x,
                    z,
                    height,
                    radius,
                });
            }
            Some("path") => {
                let mut points = Vec::new();
                while number(i) {
                    points.push(place(&mut i)?);
                }
                if points.len() < 2 {
                    return Err("a path needs two or more points: add x and z pairs".into());
                }
                let (mut height, mut climb) = (44., None);
                while i < w.len() {
                    match w[i] {
                        "height" => height = num(&w, &mut i, 12., 122.)? as f32,
                        "climb" => {
                            i += 1;
                            let mut next = |lo, hi| pair_num(&w, &mut i, lo, hi).map(|v| v as f32);
                            let (dx, dz) = (next(-1., 1.)?, next(-1., 1.)?);
                            let (from, to) = (next(-16000., 16000.)?, next(-16000., 16000.)?);
                            if to < from {
                                return Err("a climb ends before it starts: swap the two".into());
                            }
                            climb = Some(Climb {
                                dx,
                                dz,
                                from,
                                to,
                                rise: next(-1., 1.)?,
                            });
                        }
                        other => return Err(format!("unknown word {other}")),
                    }
                }
                self.paths.push(Path {
                    points,
                    height,
                    climb,
                });
            }
            Some("river") => {
                let mut points = Vec::new();
                while number(i) {
                    let (x, z) = place(&mut i)?;
                    points.push((x, z, pair_num(&w, &mut i, 1., 64.)? as f32));
                }
                if points.len() < 2 || w.get(i) != Some(&"join") {
                    return Err(
                        "a river needs two or more points of x, z and half width, then `join <x> <z>`"
                            .into(),
                    );
                }
                i += 1;
                let join = place(&mut i)?;
                self.rivers.push(River {
                    points,
                    join,
                    spring: None,
                });
            }
            Some("spring") => {
                let pool = |i: &mut usize| -> Result<(f32, f32, f32), String> {
                    let (x, z) = place(i)?;
                    Ok((x, z, pair_num(&w, i, 1., 64.)? as f32))
                };
                let source = pool(&mut i)?;
                if w.get(i) != Some(&"bend") {
                    return Err("a spring needs `bend <x> <z> <half width>` after its pool".into());
                }
                i += 1;
                let bend = pool(&mut i)?;
                if w.get(i) != Some(&"lift") {
                    return Err("a spring needs `lift <blocks>`: say how high it hangs".into());
                }
                let lift = num(&w, &mut i, 8., 200.)? as u8;
                self.rivers
                    .last_mut()
                    .ok_or("a spring feeds the river before it: add a `river` line first")?
                    .spring = Some(Spring {
                    pool: source,
                    bend,
                    lift,
                });
            }
            Some("crossing") => self.crossings.push(place(&mut i)?),
            Some("clear") => {
                let keep = match w.get(1).copied() {
                    Some("rivers") => Keep::Rivers,
                    Some("peaks") => Keep::Peaks,
                    Some("caves") => Keep::Caves,
                    Some("trees") => Keep::Trees,
                    _ => return Err("clear keeps out rivers, peaks, caves or trees".into()),
                };
                i = 2;
                let (a, b) = (place(&mut i)?, place(&mut i)?);
                self.clears.push(Clear {
                    keep,
                    lo: (a.0.min(b.0), a.1.min(b.1)),
                    hi: (a.0.max(b.0), a.1.max(b.1)),
                });
            }
            Some("mountains") => {
                let (x, z) = place(&mut i)?;
                let mut next = || pair_num(&w, &mut i, 1., 4000.).map(|v| v as f32);
                let (inner, outer) = (next()?, next()?);
                if outer <= inner {
                    return Err("the outer radius must be the larger one".into());
                }
                self.mountains = Some((x, z, inner, outer));
            }
            Some("ridge") => {
                let mut ridge = Ridge {
                    a: 0.,
                    b: 0.,
                    at: 0.,
                    width: 200.,
                    height: 0.5,
                    wave: 0.,
                    start: None,
                };
                while i < w.len() {
                    match w[i] {
                        "x" => ridge.a = num(&w, &mut i, -1., 1.)? as f32,
                        "z" => ridge.b = num(&w, &mut i, -1., 1.)? as f32,
                        "at" => ridge.at = num(&w, &mut i, -16000., 16000.)? as f32,
                        "width" => ridge.width = num(&w, &mut i, 8., 2000.)? as f32,
                        "height" => ridge.height = num(&w, &mut i, 0., 1.)? as f32,
                        "wave" => ridge.wave = num(&w, &mut i, 0., 500.)? as f32,
                        "start" => {
                            i += 1;
                            let mut next = |lo, hi| pair_num(&w, &mut i, lo, hi).map(|v| v as f32);
                            let toward = (next(-1., 1.)?, next(-1., 1.)?);
                            let (lo, hi) = (next(-16000., 16000.)?, next(-16000., 16000.)?);
                            if hi <= lo {
                                return Err("a ridge reaches full height after it starts".into());
                            }
                            ridge.start = Some((toward.0, toward.1, lo, hi));
                        }
                        other => return Err(format!("unknown word {other}")),
                    }
                }
                if ridge.a == 0. && ridge.b == 0. {
                    return Err("a ridge needs a line: give `x` or `z` a value".into());
                }
                self.ridges.push(ridge);
            }
            _ => {
                return Err(
                    "starts with pad, path, river, spring, crossing, clear, mountains or ridge"
                        .into(),
                );
            }
        }
        if i < w.len() {
            return Err(format!("unknown word {}", w[i]));
        }
        Ok(())
    }

    /// Whether a `clear` box, grown by `pad`, holds this point.
    #[inline]
    pub(super) fn clears(&self, keep: Keep, x: f32, z: f32, pad: f32) -> bool {
        self.clears.iter().any(|c| {
            c.keep == keep
                && x > c.lo.0 - pad
                && x < c.hi.0 + pad
                && z > c.lo.1 - pad
                && z < c.hi.1 + pad
        })
    }

    /// How far channels may wander here: 0 at a crossing, 1 away from them all.
    #[inline]
    pub(super) fn wander(&self, x: f32, z: f32) -> f32 {
        self.crossings.iter().fold(1., |bend: f32, &(a, b)| {
            bend.min(ramp(8., 65., (z - b).abs().max((x - a).abs())))
        })
    }

    /// Mountain mass here: the generated `ranges`, or the authored ridges.
    pub(super) fn mass(&self, seed: u32, x: f32, z: f32, ranges: f32) -> f32 {
        let Some((cx, cz, inner, outer)) = self.mountains else {
            return ranges;
        };
        let local = 1. - ramp(inner, outer, (x - cx).hypot(z - cz));
        let mut mass = 0.;
        for (n, r) in self.ridges.iter().enumerate() {
            let line = if r.b.abs() >= r.a.abs() {
                (z * r.b - r.at) + x * r.a
            } else {
                (x * r.a - r.at) + z * r.b
            };
            let line = line + r.wave * field(seed ^ (185 + 1024 * n as u32), x, z, 215.);
            let mut h = r.height * (1. - ramp(0., r.width, line.abs()));
            if let Some((dx, dz, lo, hi)) = r.start {
                h *= ramp(lo, hi, x * dx + z * dz);
            }
            mass += h;
        }
        blend(ranges, mass.min(1.), local)
    }

    /// Ground height once pads and paths have flattened it. `bank` is the
    /// distance to water, which they leave open.
    #[inline]
    pub(super) fn ground(&self, x: f32, z: f32, mut h: f32, bank: f32, fine: f32) -> f32 {
        let Some([x0, z0, x1, z1]) = self.reach else {
            return h;
        };
        if x < x0 || x > x1 || z < z0 || z > z1 {
            return h;
        }
        let water = h;
        let ease = |p: &Pad| {
            let r = p.radius;
            1. - ramp(r + 1., r + PAD_EASE, (x - p.x).hypot(z - p.z))
        };
        for p in &self.pads {
            h = blend(h, p.height, ease(p));
        }
        for path in &self.paths {
            let mut level = path.height;
            if let Some(c) = path.climb {
                level += (x * c.dx + z * c.dz - c.from).clamp(0., c.to - c.from) * c.rise;
            }
            level += fine * 0.46;
            for p in &self.pads {
                level = blend(level, p.height, ease(p));
            }
            for s in path.points.windows(2) {
                let [(a, b), (c, d)] = [s[0], s[1]];
                let (dx, dz) = (c - a, d - b);
                let t = ((x - a) * dx + (z - b) * dz) / (dx * dx + dz * dz).max(0.01);
                let t = t.clamp(0., 1.);
                let far = (x - a - t * dx).hypot(z - b - t * dz);
                h = blend(h, level, 1. - ramp(PATH.0, PATH.1, far));
            }
        }
        blend(water, h, ramp(0., 6., bank))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(lines: &[&str]) -> Result<Landmarks, String> {
        Landmarks::parse(&lines.iter().map(|l| l.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_wrong_line_says_what_to_write() {
        for (line, why) in [
            ("tower 0 0", "starts with pad"),
            ("pad 0", "a number is missing"),
            ("pad 0 0 depth 4", "unknown word depth"),
            ("pad 0 0 height 400", "a number stays 12 to 122"),
            ("path 0 0", "two or more points"),
            ("river 0 0 4 0 90 4", "join <x> <z>"),
            ("spring 0 0 9 bend 0 20 4 lift 30", "add a `river` line"),
            ("clear birds 0 0 9 9", "rivers, peaks, caves or trees"),
            ("clear caves 0 0 9 9 9", "unknown word 9"),
            ("mountains 0 0 300 200", "the larger one"),
            ("ridge at 40", "give `x` or `z` a value"),
            ("ridge x 1 at 40", "add a `mountains` line"),
        ] {
            let error = parse(&[line]).unwrap_err();
            assert!(error.contains(why), "{line}: {error}");
        }
        assert!(parse(&["crossing 0 0"; 65]).is_err());
    }

    #[test]
    fn sets_are_told_apart() {
        let id = |lines: &[&str]| parse(lines).unwrap().id;
        assert_eq!(id(&["crossing 0 8"]), id(&["crossing 0 8"]));
        assert_ne!(id(&["crossing 0 8"]), id(&["crossing 0 9"]));
        assert_ne!(id(&["crossing 0 8"]), id(&[]));
    }
}
