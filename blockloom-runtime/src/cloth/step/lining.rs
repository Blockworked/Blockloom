//! Choose one common chart for material pairs, including during a handoff.
use super::*;
use std::cell::OnceCell;
use sweep::{Fabric, Outcome};

struct Path<'a> {
    sheet: &'a Sheet,
    local: OnceCell<Fabric<'a>>,
    mapped: OnceCell<Fabric<'a>>,
}

impl<'a> Path<'a> {
    fn select(
        &self,
        other: &Sheet,
        bodies: &Bodies,
        end: &Bodies,
        time: f64,
        dt: f32,
    ) -> (ColliderHandle, &Fabric<'a>) {
        let sheet = self.sheet;
        // Equal binding charts stay local. For different charts put both rows in A.
        let map = sheet.route.filter(|r| {
            r.binding.side == Side::B && other.route.is_some_and(|s| s.binding.side == Side::A)
        });
        let (handle, cell) = map.map_or((sheet.collider, &self.local), |r| (r.image, &self.mapped));
        let nodes = cell.get_or_init(|| {
            let mut a: Vec<_> = bodies.soft_bodies[sheet.handle]
                .particle_positions()
                .collect();
            let mut b: Vec<_> = end.soft_bodies[sheet.handle].particle_positions().collect();
            let pad = sheet.route.map_or(0., |r| {
                let chords = Chords::new(sheet, &bodies.soft_bodies[sheet.handle], time);
                curve::particles(r, &chords, map.is_some(), time, dt, &a, &b)
            });
            if let Some(r) = map {
                for (points, t) in [(&mut a, time), (&mut b, time + f64::from(dt))] {
                    let pose = r.frame(t).pose;
                    for p in points {
                        *p = pose * *p;
                    }
                }
            }
            let bend = if dt > 0. { sheet.pin_bend } else { 0. };
            Fabric::new(a, b, &sheet.faces, pad + bend)
        });
        (handle, nodes)
    }
}

impl Tick {
    pub(super) fn pairs(
        &self,
        bodies: &Bodies,
        end: &Bodies,
        shapes: &Shapes,
        time: f64,
        dt: f32,
        mut admission: Option<&mut Admission>,
    ) -> Result<f32> {
        if self.sheets.len() < 2 {
            return Ok(1.);
        }
        let paths: Vec<_> = self
            .sheets
            .iter()
            .map(|sheet| Path {
                sheet,
                local: OnceCell::new(),
                mapped: OnceCell::new(),
            })
            .collect();
        let mut fraction = 1_f32;
        for (i, l) in paths.iter().enumerate() {
            let ca = &shapes.colliders[l.sheet.collider];
            for r in &paths[i + 1..] {
                if l.sheet.ignored.contains(&r.sheet.collider) {
                    continue;
                }
                let cb = &shapes.colliders[r.sheet.collider];
                if !ca.collision_groups().test(cb.collision_groups())
                    || !ca.solver_groups().test(cb.solver_groups())
                {
                    continue;
                }
                let (ha, a) = l.select(r.sheet, bodies, end, time, dt);
                let (hb, b) = r.select(l.sheet, bodies, end, time, dt);
                let margin = l.sheet.margin + r.sheet.margin;
                let pad = a.padding + b.padding;
                match a.inspect(b, margin) {
                    Outcome::Clear => {}
                    Outcome::Unsupported => return Err(BAD_STATE),
                    Outcome::Hit(_) | Outcome::Refine(_) if pad > curve::RESOLUTION => {
                        fraction = fraction.min(0.9 * (curve::RESOLUTION / pad).sqrt());
                    }
                    Outcome::Hit(f) if f >= 1. - 2e-6 => {}
                    Outcome::Hit(f) | Outcome::Refine(f) => fraction = fraction.min(f),
                    Outcome::Touching => {
                        if let Some(allow) = admission.as_deref_mut() {
                            allow.touching.insert((ha, hb));
                            continue;
                        }
                        if [l.sheet, r.sheet]
                            .iter()
                            .any(|s| s.initial && s.report.segments == 0)
                            && a.inspect(b, margin * 0.9) == Outcome::Touching
                        {
                            return Err(
                                "Cloth surfaces overlap at rest: separate the sheets or change layers",
                            );
                        }
                        if a.blocked(b, &l.sheet.prescribed, &r.sheet.prescribed, margin) {
                            return Err(
                                "Cloth pins trapped against another sheet: separate the pin paths or change layers",
                            );
                        }
                        let travel = a.relative_travel(b) + 2. * pad;
                        let stride = 0.75 * margin;
                        if travel > stride * 1.001 {
                            fraction = fraction.min(stride / travel);
                        }
                    }
                }
            }
        }
        Ok(fraction)
    }
}

// Both direct bindings use the original material indices in Rapier's contact slots.
pub(super) fn impulses(
    sheet: &bevy_rapier3d::rapier::dynamics::SoftBody,
    handle: ColliderHandle,
    pair: &bevy_rapier3d::rapier::geometry::ContactPair,
    mut report: impl FnMut(Vec3, f32, &[u32], &[f32]),
) {
    let Some(soft) = pair.soft() else {
        return;
    };
    let mesh = sheet.mesh_of(handle).unwrap();
    for pass in &soft.vertex_passes {
        for hit in &pass.hits {
            for c in pass.candidates_of(hit) {
                let impulse = c.dir * c.impulse + c.tangent_impulse;
                if pass.surface == handle {
                    report(
                        impulse,
                        c.impulse,
                        mesh.element(c.element as usize),
                        &c.weights,
                    );
                } else {
                    report(-impulse, c.impulse, &[hit.vertex], &[1.]);
                }
            }
        }
    }
    if let Some(pass) = &soft.edges {
        for c in &pass.candidates {
            let impulse = c.dir * c.impulse + c.tangent_impulse;
            if pass.own == handle {
                report(impulse, c.impulse, &mesh.edge_vertices(c.edge), &c.bcoords);
            } else {
                report(
                    -impulse,
                    c.impulse,
                    &mesh.edge_vertices(c.other_edge),
                    &c.other_bcoords,
                );
            }
        }
    }
}
