//! Recover each cut vertex from its material UV in the accepted, unfolded frame.
use super::*;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
pub(super) struct Instant {
    entrance: Vec3,
    destination: Vec3,
    normal: Vec3,
    turn: Quat,
}

impl Instant {
    pub(super) fn at(interval: PortalInterval, alpha: f32) -> Self {
        let time = interval.start + (interval.end - interval.start) * f64::from(alpha);
        // Independent closed form for this two-second shuttle, including both reversals.
        let phase = time.rem_euclid(2.);
        let t = phase.rem_euclid(1.);
        let displacement = if t < 0.25 {
            t
        } else if t > 0.75 {
            1. - t
        } else {
            0.375 - 2. * (t - 0.5).powi(2)
        };
        let d = (if phase < 1. {
            displacement
        } else {
            -displacement
        }) as f32;
        let rotation = |speed: [f32; 3]| Quat::from_scaled_axis(Vec3::from(speed) * d.to_radians());
        let entrance = rotation(MOTION.angular_velocity);
        Self {
            entrance: Vec3::from(MOTION.velocity) * d,
            destination: DESTINATION + Vec3::from(MOTION.to_velocity) * d,
            normal: entrance * Vec3::X,
            turn: rotation(MOTION.to_angular_velocity) * entrance.inverse(),
        }
    }

    fn point(self, p: Vec3) -> Vec3 {
        self.destination + self.turn * (p - self.entrance)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn pose(self, pose: Transform) -> Transform {
        Transform::from_translation(self.point(pose.translation))
            .with_rotation((self.turn * pose.rotation).normalize())
    }
}

pub(super) fn points(surface: &Surface, alpha: f32) -> Vec<Vec3> {
    let frame = surface.frame.as_ref().unwrap();
    frame
        .previous
        .iter()
        .zip(&frame.current)
        .map(|(&a, &b)| a.lerp(b, alpha))
        .collect()
}

fn material_point(uv: Vec2, grid: [u32; 2], triangles: &[[u32; 3]], points: &[Vec3]) -> Vec3 {
    let [cols, rows] = grid;
    let p = uv * Vec2::new((cols - 1) as f32, (rows - 1) as f32);
    let i = (p.x as u32).min(cols - 2);
    let j = (p.y as u32).min(rows - 2);
    let index = (2 * (i * (rows - 1) + j)) as usize;
    for &face in &triangles[index..index + 2] {
        let [a, b, c] = face.map(|id| Vec2::new((id / rows) as f32, (id % rows) as f32));
        let area = (b - a).perp_dot(c - a);
        let v = (p - a).perp_dot(c - a) / area;
        let w = (b - a).perp_dot(p - a) / area;
        let u = 1. - v - w;
        if u.min(v).min(w) >= -0.000002 {
            let [a, b, c] = face.map(|id| points[id as usize]);
            return u * a + v * b + w * c;
        }
    }
    panic!("missing material at {uv}");
}

#[derive(Default, Debug)]
pub(super) struct Errors {
    samples: usize,
    vertices: usize,
    mouth: f32,
    position: f32,
    pin: f32,
    outside_pin: f32,
    surface_area: f32,
    uv_area: f32,
}

impl Errors {
    pub(super) fn inspect(&mut self, app: &App, time: PortalInterval, alpha: f32) {
        self.samples += 1;
        let reference = Instant::at(time, alpha);
        let world = app.world();
        let views = world.resource::<RoomViews>();
        let sampled = views.moving_geometry().unwrap().surface_door().unwrap();
        let [a, b] = sampled.openings;
        let vector = |v: [f32; 3]| Vec3::from_array(v);
        let normal = vector(a.normal.to_array());
        self.mouth = self
            .mouth
            .max(reference.entrance.distance(vector(a.centre.to_array())))
            .max(reference.normal.distance(normal))
            .max(reference.destination.distance(vector(b.centre.to_array())))
            .max((reference.turn * normal).distance(-vector(b.normal.to_array())));
        let rod = world.get::<Transform>(who(app, "rail")).unwrap();
        let canvas = who(app, "canvas");
        let surface = world.get::<Surface>(canvas).unwrap();
        let frame = surface.frame.as_ref().unwrap();
        assert_eq!(frame.side, Some(Side::A));
        // One accepted cloth frame per fixed interval, regardless of how many were drained.
        let end = frame.tick as f64 / 60.;
        assert!((time.end - end).abs() < 0.000001, "{time:?}, frame {end}");
        assert!((time.start - (end - 1. / 60.)).abs() < 0.000001, "{time:?}");
        let grid = surface.spec.grid;
        let points = points(surface, alpha);
        let triangles = surface.spec.triangles();
        let full: f32 = triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| points[i as usize]);
                0.5 * (b - a).cross(c - a).length()
            })
            .sum();
        let mut seams = [BTreeSet::new(), BTreeSet::new()];
        let mut area = 0.;
        let mut uv_area = 0.;
        let mut pins = BTreeSet::new();
        for (part, id) in portal::parts(app, canvas).into_iter().enumerate() {
            let pose = world.get::<Transform>(id).unwrap();
            let mesh = portal::piece(app, id);
            assert_eq!(world.get::<Aabb>(id), mesh.get_aabb().as_ref());
            let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
            else {
                panic!()
            };
            let xyz = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            let normals = mesh
                .attribute(Mesh::ATTRIBUTE_NORMAL)
                .unwrap()
                .as_float3()
                .unwrap();
            self.vertices += xyz.len();
            for (k, &material) in uv.iter().enumerate() {
                let coord = Vec2::from(material);
                let p = material_point(coord, grid, &triangles, &points);
                let depth = (p - reference.entrance).dot(reference.normal);
                let actual = pose.transform_point(xyz[k].into());
                let project = |p: Vec3| if part == 0 { p } else { reference.point(p) };
                self.position = self.position.max(actual.distance(project(p)));
                assert!(
                    if part == 0 {
                        depth <= 0.00011
                    } else {
                        depth >= -0.00011
                    },
                    "{part} depth {depth}"
                );
                let cell = coord * Vec2::new((grid[0] - 1) as f32, (grid[1] - 1) as f32);
                if !cell.abs_diff_eq(cell.round(), 0.00001) {
                    seams[part].insert(material.map(f32::to_bits));
                } else if coord.y == 0. {
                    let particle = cell.x.round() as u32 * grid[1];
                    let local = CLOTH - RAIL + Vec3::from(surface.spec.rest(particle));
                    self.pin = self
                        .pin
                        .max(actual.distance(project(rod.transform_point(local))));
                    pins.insert(particle);
                }
            }
            let indices = mesh.indices().unwrap().iter().collect::<Vec<_>>();
            for face in indices.chunks_exact(3) {
                let [a, b, c] = [0, 1, 2].map(|i| Vec2::from(uv[face[i]]));
                let orientation = (b - a).perp_dot(c - a);
                let [p, q, r] = [0, 1, 2].map(|i| Vec3::from(xyz[face[i]]));
                let n = (q - p).cross(r - p);
                assert!(
                    orientation > 0. && n.dot(Vec3::from(normals[face[0]])) > 0.,
                    "winding {face:?}"
                );
                area += 0.5 * n.length();
                uv_area += 0.5 * orientation;
            }
        }
        assert_eq!(pins.len(), surface.spec.pins.len());
        assert!(!seams[0].is_empty() && seams[0] == seams[1]);
        self.surface_area = self.surface_area.max((area - full).abs());
        self.uv_area = self.uv_area.max((uv_area - 1.).abs());
        let outside = who(app, "outside");
        assert_eq!(
            world
                .get::<Surface>(outside)
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .side,
            None
        );
        let xyz = mesh(app, outside)
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        for &i in &surface.spec.pins {
            let local = OUTSIDE - RAIL + Vec3::from(surface.spec.rest(i));
            self.outside_pin = self
                .outside_pin
                .max(rod.transform_point(local).distance(xyz[i as usize].into()));
        }
    }

    pub(super) fn check(self, name: &str) {
        eprintln!("{name} moving curtain maximum errors {self:?}");
        assert!(self.samples > 0 && self.vertices > 0);
        assert!(self.mouth < 0.00001 && self.position < 0.00002);
        assert!(self.pin < 0.00002 && self.outside_pin < 0.00002);
        assert!(self.surface_area < 0.00001 && self.uv_area < 0.00001);
    }
}
