//! Two moving material faces share the rigid primitive sweep's time and gap rules.
use super::*;
use std::cell::OnceCell;

#[derive(Clone, Copy)]
struct Bounds {
    lo: Vec3,
    hi: Vec3,
}

impl Bounds {
    fn new(start: &[Vec3], end: &[Vec3]) -> Self {
        let mut lo = start[0];
        let mut hi = lo;
        for &p in start.iter().chain(end) {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        Self { lo, hi }
    }

    fn overlaps(self, other: Self, margin: f32) -> bool {
        let skin = Vec3::splat(margin + CONTACT as f32);
        (self.lo - skin).cmple(other.hi).all() && (self.hi + skin).cmpge(other.lo).all()
    }
}

struct Path {
    bounds: Bounds,
    start: Face,
    end: Face,
}

impl Path {
    fn sample(&self, t: f64) -> Face {
        std::array::from_fn(|i| self.start[i].lerp(self.end[i], t))
    }
}

struct Pair<'a> {
    a: &'a Path,
    b: &'a Path,
    skin: f64,
    padding: f64,
}

impl Cast for Pair<'_> {
    fn at(&self, t: f64) -> Sample {
        let delta = geometry::between(self.a.sample(t), self.b.sample(t));
        Sample {
            t,
            inverse: DQuat::IDENTITY,
            normal: delta.normalize_or_zero(),
            gap: delta.length() - self.skin,
        }
    }

    fn gap(&self, at: Sample, n: DVec3) -> f64 {
        let min = |points: Face, n: DVec3| {
            points
                .into_iter()
                .map(|p| p.dot(n))
                .fold(f64::INFINITY, f64::min)
        };
        min(self.a.sample(at.t), n) + min(self.b.sample(at.t), -n) - self.skin
    }

    fn limits(&self) -> Limits {
        let travel = |p: &Path| {
            (0..3)
                .map(|i| p.start[i].distance(p.end[i]))
                .fold(0., f64::max)
        };
        let scale = |p: &Path| {
            p.start
                .iter()
                .map(|v| v.abs().max_element())
                .fold(1., f64::max)
        };
        Limits {
            travel: travel(self.a) + travel(self.b),
            scale: scale(self.a) + scale(self.b) + self.skin,
            padding: self.padding,
            linear: true,
        }
    }
}

pub(in crate::cloth) struct Fabric<'a> {
    bounds: Bounds,
    start: Vec<Vec3>,
    end: Vec<Vec3>,
    faces: &'a [[u32; 3]],
    paths: OnceCell<Vec<Path>>,
    pub padding: f32,
}

impl<'a> Fabric<'a> {
    pub fn new(start: Vec<Vec3>, end: Vec<Vec3>, faces: &'a [[u32; 3]], padding: f32) -> Self {
        Self {
            bounds: Bounds::new(&start, &end),
            start,
            end,
            faces,
            paths: OnceCell::new(),
            padding,
        }
    }

    fn triangles(&self) -> &[Path] {
        self.paths.get_or_init(|| self.paths(self.faces))
    }

    fn paths(&self, faces: &[[u32; 3]]) -> Vec<Path> {
        faces
            .iter()
            .map(|indices| {
                let start = indices.map(|i| self.start[i as usize]);
                let end = indices.map(|i| self.end[i as usize]);
                Path {
                    bounds: Bounds::new(&start, &end),
                    start: start.map(|v| v.as_dvec3()),
                    end: end.map(|v| v.as_dvec3()),
                }
            })
            .collect()
    }

    pub fn blocked(
        &self,
        other: &Self,
        left: &[[u32; 3]],
        right: &[[u32; 3]],
        margin: f32,
    ) -> bool {
        if left.is_empty() || right.is_empty() {
            return false;
        }
        let skin = margin * 0.9 + self.padding + other.padding;
        self.inspect_paths(other, skin, &self.paths(left), &other.paths(right)) != Outcome::Clear
    }

    pub fn relative_travel(&self, other: &Self) -> f32 {
        let common = self.end[0] - self.start[0];
        let travel = |s: &Self| {
            s.start
                .iter()
                .zip(&s.end)
                .map(|(&a, &b)| (b - a - common).length())
                .fold(0., f32::max)
        };
        travel(self) + travel(other)
    }

    pub fn inspect(&self, other: &Self, margin: f32) -> Outcome {
        let padding = self.padding + other.padding;
        let skin = margin + padding;
        if !skin.is_finite() || skin < 0. {
            return Outcome::Unsupported;
        }
        if !self.bounds.overlaps(other.bounds, skin) {
            return Outcome::Clear;
        }
        self.inspect_paths(other, skin, self.triangles(), other.triangles())
    }

    fn inspect_paths(&self, other: &Self, skin: f32, left: &[Path], right: &[Path]) -> Outcome {
        let padding = self.padding + other.padding;
        let mut hit = 1.;
        let mut result = Outcome::Clear;
        for a in left {
            if !a.bounds.overlaps(other.bounds, skin) {
                continue;
            }
            for b in right {
                if !b.bounds.overlaps(a.bounds, skin) {
                    continue;
                }
                let path = Pair {
                    a,
                    b,
                    skin: skin.into(),
                    padding: padding.into(),
                };
                match path.first(hit, BUDGET) {
                    Outcome::Clear => {}
                    r @ (Outcome::Hit(t) | Outcome::Refine(t)) => {
                        if f64::from(t) <= hit {
                            result = r;
                            hit = t.into();
                        }
                    }
                    r => return r,
                }
            }
        }
        result
    }
}

#[test]
fn opposing_edges_meet_then_clear_with_no_vertex_over_the_other_sheet() {
    let face = [[0, 1, 2]];
    let a = vec![Vec3::NEG_X, Vec3::X, Vec3::X + Vec3::Y * 0.2];
    let b = vec![Vec3::NEG_Y, Vec3::Y, Vec3::X * 0.2 - Vec3::Y];
    let move_by = |v: Vec<Vec3>, z: f32| {
        Fabric::new(
            v.iter().map(|&p| p + z * Vec3::Z).collect(),
            v.iter().map(|&p| p - z * Vec3::Z).collect(),
            &face,
            0.,
        )
    };
    let a = move_by(a, 0.11);
    let b = move_by(b, -0.09);
    for outcome in [a.inspect(&b, 0.01), b.inspect(&a, 0.01)] {
        assert!(
            matches!(outcome,Outcome::Hit(t) if (t-0.475).abs()<1e-5),
            "{outcome:?}"
        );
    }
}
