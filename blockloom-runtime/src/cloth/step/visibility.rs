//! A material point may be in this room or visible through the finite cut.
use super::*;
use blockloom_core::physics::{doorway::PLANE_EPSILON, doorway3::Opening3};

impl Admission {
    // Sensors do not generate solver rows. Test the visible triangles before
    // letting Rapier report an overlap with the complete material mesh.
    pub(crate) fn sensor(
        &self,
        doors: &Doorways3,
        ctx: &rp::PairFilterContextView,
    ) -> Option<bool> {
        use bevy_rapier3d::rapier::parry::{query::intersection_test, shape::Triangle};
        if self.openings.is_empty() {
            return None;
        }
        let raw = ctx.raw;
        let (a, b) = (raw.collider1, raw.collider2);
        let (surface, sensor, &(side, lip)) = [(a, b), (b, a)].into_iter().find_map(|(h, t)| {
            self.openings
                .get(&h)
                .map(|entry| (&raw.colliders[h], &raw.colliders[t], entry))
        })?;
        let origin = sensor
            .parent()
            .map_or(sensor.translation(), |h| raw.bodies[h].translation());
        if doors.continuous(origin).is_none_or(|(_, s)| s != side)
            || (lip.depth(origin.to_array().into()) > PLANE_EPSILON
                && lip.overlaps(origin.to_array().into(), default()))
        {
            return Some(false);
        }
        let area = sensor.compute_aabb();
        let centre = area.center().to_array().into();
        let half = area.half_extents().to_array().into();
        if lip.depth(centre) + lip.normal.abs().dot(half) <= PLANE_EPSILON
            || lip.overlaps(centre, -half)
        {
            return Some(true);
        }
        let mesh = surface.shape().as_trimesh().expect("direct cloth mesh");
        let positions = mesh
            .vertices()
            .iter()
            .map(|&p| *surface.position() * p)
            .collect::<Vec<_>>();
        let window = Window {
            lip,
            linear: 0.,
            turn: 0.,
        };
        let view = Window::trim(
            Some(window),
            false,
            &positions,
            &positions,
            mesh.indices(),
            0.,
        );
        Some(view.faces.iter().any(|face| {
            let [a, b, c] = face.map(|i| view.start[i as usize]);
            intersection_test(
                sensor.position(),
                sensor.shape(),
                &Pose::IDENTITY,
                &Triangle::new(a, b, c),
            )
            .is_ok_and(|hit| hit.intersecting)
        }))
    }

    pub(crate) fn clip(&self, ctx: &mut rp::ContactModificationContextView) -> bool {
        if self.openings.is_empty() {
            return false;
        }
        let raw = &mut *ctx.raw;
        let Some((h, lip)) = [raw.collider1, raw.collider2]
            .into_iter()
            .find_map(|h| self.openings.get(&h).map(|(_, lip)| (h, lip)))
        else {
            return false;
        };
        // Sheet pairs already share one chart. Neither has a rigid overhang.
        let first = h == raw.collider1;
        let colliders = raw.colliders;
        let collider = &colliders[h];
        let mesh = collider.shape().as_trimesh().expect("direct cloth mesh");
        let Some(rows) = raw.rigid_mut() else {
            return true;
        };
        let visible = |point: Vec3| {
            let p = point.to_array().into();
            lip.depth(p) <= PLANE_EPSILON || lip.overlaps(p, Default::default())
        };
        rows.solver_contacts
            .retain(|row| visible(if first { row.anchor1 } else { row.anchor2 }));
        rows.retain_soft_vertices(|i| visible(*collider.position() * mesh.vertices()[i as usize]));
        true
    }
}

#[derive(Clone, Copy)]
pub(super) struct Window {
    lip: Opening3,
    linear: f32,
    turn: f32,
}

impl Window {
    pub(super) fn new(
        route: Option<portal::Route>,
        observer: Option<portal::Route>,
        time: f64,
        dt: f32,
    ) -> Option<Self> {
        let link = route?.binding;
        let side = if observer.is_some() {
            link.side.other()
        } else {
            link.side
        };
        let lip = link.rest.sample(link.motion, time).door.openings[side as usize];
        let (linear, turn) = link.motion.map_or((0., 0.), |motion| {
            (
                motion.linear(side).length() * dt,
                motion.angular(side).length() * dt,
            )
        });
        Some(Self { lip, linear, turn })
    }

    // Exclude only if the entire possible contact volume stays behind the wall.
    pub(super) fn hidden(self, lo: Vec3, hi: Vec3, other: bool) -> bool {
        let centre = 0.5 * (hi + lo);
        let half = 0.5 * (hi - lo);
        let point = centre.to_array().into();
        let radius =
            centre.distance(self.lip.centre.to_array().into()) + half.length() + self.linear;
        let travel = self.linear + radius * self.turn;
        let extent = half.to_array().into();
        let depth = self.lip.depth(point) * if other { -1. } else { 1. };
        depth > self.lip.normal.abs().dot(extent) + travel + PLANE_EPSILON
            && !self.lip.overlaps(point, extent + travel)
    }
}

// The cast sees only the exposed part of the original material.
// The solver still uses the original topology and barycentric coordinates.
pub(super) struct Visible<'a> {
    pub start: std::borrow::Cow<'a, [Vec3]>,
    pub end: std::borrow::Cow<'a, [Vec3]>,
    pub faces: std::borrow::Cow<'a, [[u32; 3]]>,
    pub motion: f32,
}

#[derive(Clone, Copy)]
struct Node {
    a: Vec3,
    b: Vec3,
    inside: [f32; 5],
}

impl Node {
    fn between(self, other: Self, plane: usize) -> Self {
        let t = self.inside[plane] / (self.inside[plane] - other.inside[plane]);
        Self {
            a: self.a.lerp(other.a, t),
            b: self.b.lerp(other.b, t),
            inside: std::array::from_fn(|j| {
                self.inside[j] + t * (other.inside[j] - self.inside[j])
            }),
        }
    }
}

impl Window {
    pub(super) fn trim<'a>(
        window: Option<Self>,
        other: bool,
        start: &'a [Vec3],
        end: &'a [Vec3],
        faces: &'a [[u32; 3]],
        pad: f32,
    ) -> Visible<'a> {
        let whole = Visible {
            start: start.into(),
            end: end.into(),
            faces: faces.into(),
            motion: 0.,
        };
        let Some(w) = window else { return whole };
        let c = Vec3::from_array(w.lip.centre.to_array());
        let n = Vec3::from_array(w.lip.normal.to_array()) * if other { -1. } else { 1. };
        let u = Vec3::from_array(w.lip.right.to_array());
        let v = Vec3::from_array(w.lip.up.to_array());
        let planes = [
            (-n, 0.),
            (u, w.lip.half.x),
            (-u, w.lip.half.x),
            (v, w.lip.half.y),
            (-v, w.lip.half.y),
        ];
        let mut travel = 0_f32;
        let mut radius = 0_f32;
        for (&a, &b) in start.iter().zip(end) {
            radius = radius.max(c.distance_squared(a)).max(c.distance_squared(b));
            travel = travel.max(a.distance_squared(b));
        }
        let drift = w.linear + (radius.sqrt() + pad + w.linear) * w.turn + pad;
        // Each material coordinate retains any point exposed at any time along the chord.
        let node = |i: u32| {
            let a = start[i as usize];
            let b = end[i as usize];
            let inside = planes.map(|(axis, limit)| {
                limit + PLANE_EPSILON + drift + axis.dot(a - c).max(axis.dot(b - c))
            });
            Node { a, b, inside }
        };
        let front = |p: &Node| p.inside[0] >= 0.;
        let opening = |p: &Node| p.inside[1..].iter().all(|&d| d >= 0.);
        if (0..start.len() as u32).all(|i| front(&node(i)))
            || (0..start.len() as u32).all(|i| opening(&node(i)))
        {
            return Visible {
                motion: drift + travel.sqrt(),
                ..whole
            };
        }
        let mut first = Vec::new();
        let mut last = Vec::new();
        let mut indices = Vec::new();
        let mut emit = |polygon: &[Node]| {
            if polygon.len() < 3 {
                return;
            }
            let base = first.len() as u32;
            for p in polygon {
                first.push(p.a);
                last.push(p.b);
            }
            for j in 2..polygon.len() as u32 {
                indices.push([base, base + j - 1, base + j]);
            }
        };
        let mut poly = Vec::with_capacity(8);
        let mut next = Vec::with_capacity(8);
        for &face in faces {
            let tri = face.map(node);
            if tri.iter().all(front) || tri.iter().all(opening) {
                emit(&tri);
                continue;
            }
            for region in [0..1, 1..5] {
                poly.clear();
                poly.extend(tri);
                for k in region {
                    let Some(mut previous) = poly.last().copied() else {
                        break;
                    };
                    next.clear();
                    for &p in &poly {
                        if (previous.inside[k] >= 0.) != (p.inside[k] >= 0.) {
                            next.push(previous.between(p, k));
                        }
                        if p.inside[k] >= 0. {
                            next.push(p);
                        }
                        previous = p;
                    }
                    std::mem::swap(&mut poly, &mut next);
                }
                emit(&poly);
            }
        }
        Visible {
            start: first.into(),
            end: last.into(),
            faces: indices.into(),
            motion: drift + travel.sqrt(),
        }
    }
}

#[test]
fn the_swept_opening_keeps_every_exposed_material_point_on_a_deforming_face() {
    use bevy_rapier3d::rapier::parry::{query::PointQuery, shape::Triangle};
    let lip = Opening3 {
        centre: [0.; 3].into(),
        right: [0., 0., -1.].into(),
        up: [0., 1., 0.].into(),
        normal: [1., 0., 0.].into(),
        half: [0.45, 0.5].into(),
    };
    let a = [
        Vec3::new(-0.3, 0.21, 0.1),
        Vec3::new(-0.3, 0.92, 0.3),
        Vec3::new(-0.3, 0.26, 0.96),
    ];
    let b = [
        a[0] + Vec3::Y * 0.03,
        a[1] - Vec3::Z * 0.04,
        a[2] - Vec3::X * 0.06,
    ];
    for (linear, turn, end) in [(0., 0., &a), (0.04, 0.12, &b)] {
        let view = Window::trim(
            Some(Window { lip, linear, turn }),
            true,
            &a,
            end,
            &[[0, 1, 2]],
            0.,
        );
        assert!(!view.faces.is_empty());
        assert!(view.start.iter().all(|p| p.y < 0.9 && p.z < 0.9));
        let mut exposed = 0;
        let mut hidden = 0;
        for step in 0..=16 {
            let t = step as f32 / 16.;
            let at = |i: usize| a[i].lerp(end[i], t);
            for i in 0..=16 {
                for j in 0..=16 - i {
                    let p =
                        (at(0) * (16 - i - j) as f32 + at(1) * i as f32 + at(2) * j as f32) / 16.;
                    let q = Quat::from_rotation_x(-t * turn) * (p - Vec3::Y * (linear * t));
                    let inside = q.y.abs() <= 0.5 && q.z.abs() <= 0.45;
                    let covered = view.faces.iter().any(|f| {
                        let [x, y, z] =
                            f.map(|id| view.start[id as usize].lerp(view.end[id as usize], t));
                        Triangle::new(x, y, z).distance_to_local_point(p, false) < 1e-5
                    });
                    if inside {
                        assert!(covered, "missing {p} at {t}");
                        exposed += 1;
                    } else if !covered {
                        hidden += 1;
                    } else if turn == 0. {
                        assert!(q.y.abs() <= 0.5002 && q.z.abs() <= 0.4502);
                    }
                }
            }
        }
        assert!(exposed > 0 && hidden > 0);
    }
}
