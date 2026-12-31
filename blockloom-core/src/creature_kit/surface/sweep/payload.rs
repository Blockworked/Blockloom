//! A contact point can hold while the rest of a moving part cuts through the load.
use super::{contact::Load, *};

#[derive(Clone, Copy)]
struct Bounds {
    lo: Vec3,
    hi: Vec3,
}

impl Bounds {
    fn join(self, b: Self) -> Self {
        Self {
            lo: self.lo.min(b.lo),
            hi: self.hi.max(b.hi),
        }
    }

    fn at(self, pose: Pose) -> Self {
        let half = (self.hi - self.lo) * 0.5;
        let p = pose.point((self.hi + self.lo) * 0.5);
        let m = glam::Mat3::from_quat(pose.turn);
        let h = (m.x_axis * half.x).abs() + (m.y_axis * half.y).abs() + (m.z_axis * half.z).abs();
        Self {
            lo: p - h,
            hi: p + h,
        }
    }

    fn intersects(self, half: Vec3) -> bool {
        self.lo.cmple(half).all() && self.hi.cmpge(-half).all()
    }
}

fn sections(s: &Shape) -> Vec<Bounds> {
    if !s.cells.is_empty() {
        // One slice per longitudinal coordinate. Keep the full stepped perimeter.
        let mut slices = BTreeMap::<i16, Bounds>::new();
        for cell in &s.cells {
            let lo = Vec3::from(cell.map(f32::from)) * 3.125;
            let part = Bounds {
                lo,
                hi: lo + Vec3::splat(3.125),
            };
            slices
                .entry(cell[0])
                .and_modify(|x| *x = x.join(part))
                .or_insert(part);
        }
        return slices.into_values().collect();
    }
    s.form
        .strips
        .iter()
        .flat_map(|layer| {
            let ring = |r: &Ring| {
                let p = Vec3::new(r[0], r[1], if s.flat { 0. } else { r[2] });
                let h = Vec3::new(0., r[3], if s.flat { 0. } else { r[4] });
                Bounds {
                    lo: p - h,
                    hi: p + h,
                }
            };
            layer
                .knots
                .windows(2)
                .map(move |pair| ring(&pair[0]).join(ring(&pair[1])))
        })
        .collect()
}

fn first_hit(
    s: &Shape,
    load: &Load,
    tolerance: Vec3,
    budget: &mut usize,
) -> Result<Option<usize>, String> {
    let count = s.poses.len().max(load.poses.len());
    let mut detail = None;
    let full = Bounds {
        lo: s.min,
        hi: s.max,
    };
    for i in 0..count {
        let relative = |j: usize| {
            let mut p = s.pose(j);
            p.at -= load.poses[j.min(load.poses.len() - 1)].at;
            p
        };
        let (a, b) = (relative(i), relative(i + 1));
        let r = s.min.abs().max(s.max.abs()).length();
        let angle = a.turn.angle_between(b.turn);
        // A swept interval is enclosed by its end bounds plus the maximum rigid arc deviation.
        let extent = load.half - tolerance + Vec3::splat(r * angle * angle * 0.125);
        let sweep = |segment: Bounds| segment.at(a).join(segment.at(b));
        if !sweep(full).intersects(extent) {
            continue;
        }
        let detail = detail.get_or_insert_with(|| sections(s));
        *budget = budget
            .checked_sub(detail.len())
            .ok_or("Payload clearance too complex: reduce sections or shorten the trajectory")?;
        // A planar collider closes concavities. Check the union's hull, including empty ink.
        let hit = if s.flat {
            detail
                .iter()
                .copied()
                .map(sweep)
                .reduce(Bounds::join)
                .is_some_and(|bounds| bounds.intersects(extent))
        } else {
            detail.iter().any(|part| sweep(*part).intersects(extent))
        };
        if hit {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

pub(super) fn validate(
    book: &Book,
    shapes: &BTreeMap<String, Shape>,
    loads: &BTreeMap<String, Load>,
) -> Result<(), String> {
    let mut budget = 8_000_000;
    for (name, load) in loads {
        for (path, s) in shapes {
            if name == path {
                continue;
            }
            let mut tolerance = Vec3::ZERO;
            for pad in &book.contacts {
                if pad.part == *path && pad.target == *name {
                    // Allow at most one millimetre on the declared face. Never shrink other axes.
                    for axis in 0..3 {
                        if (pad.face[axis].abs() - load.half[axis]).abs() < 0.0001 {
                            tolerance[axis] = (load.half[axis] * 0.025).min(0.10);
                        }
                    }
                }
            }
            if let Some(i) = first_hit(s, load, tolerance, &mut budget)? {
                return Err(format!(
                    "{path} enters the clearance envelope of {name} at key {i}: trim the profile or move the part away before release"
                ));
            }
        }
    }
    Ok(())
}
