//! Box shell with one locked point load. All local coordinates are pivot-relative.

use super::{Assembly, Error, MeshMass, Spec, name};

pub(super) type V = [f64; 3];
type Tensor = [f64; 6];

fn add(a: V, b: V) -> V {
    [0, 1, 2].map(|i| a[i] + b[i])
}
fn sub(a: V, b: V) -> V {
    [0, 1, 2].map(|i| a[i] - b[i])
}
pub(super) fn times(a: V, k: f64) -> V {
    a.map(|v| v * k)
}
pub(super) fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross([x, y, z]: V, [a, b, c]: V) -> V {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}

fn rotate(q: [f32; 4], p: V, inverse: bool) -> V {
    let [x, y, z, w] = q.map(f64::from);
    let v = [x, y, z];
    let c = cross(v, p);
    add(
        p,
        times(
            add(times(c, if inverse { -w } else { w }), cross(v, c)),
            2. / (dot(v, v) + w * w),
        ),
    )
}

fn mul([a, b, c, d, e, f]: Tensor, v: V) -> V {
    [dot([a, d, e], v), dot([d, b, f], v), dot([e, f, c], v)]
}

fn solve([a, b, c, d, e, f]: Tensor, rhs: V) -> Result<V, Error> {
    let k = [
        b * c - f * f,
        a * c - e * e,
        a * b - d * d,
        e * f - c * d,
        d * f - b * e,
        d * e - a * f,
    ];
    let det = a * k[0] + d * k[3] + e * k[4];
    if !det.is_finite() || det <= (a + b + c).powi(3) * 1e-10 {
        return Err(Error::bad_argument(
            "Ill-conditioned inertia: choose a more compact carrier or reduce its load",
        ));
    }
    Ok(times(mul(k, rhs), 1. / det))
}

#[derive(Clone, Copy)]
pub(super) struct Moments {
    pub mass: f64,
    pub center: V,
    inertia: Tensor,
    port: V,
}

impl Moments {
    pub fn for_load(body: &Assembly, voxel: f32, dry_mass: f64, spec: &Spec, stored: u32) -> Self {
        let size = body.grid.size.map(|n| f64::from(n) * f64::from(voxel));
        let port = [0, 1, 2]
            .map(|i| (f64::from(spec.cell[i]) + 0.5) * f64::from(voxel) - f64::from(body.pivot[i]));
        let dry = sub(times(size, 0.5), body.pivot.map(f64::from));
        let offset = sub(port, dry);
        let load = f64::from(stored) * f64::from(spec.grams_per_unit) / 1000.;
        let mass = dry_mass + load;
        let center = add(dry, times(offset, load / mass));
        let mu = dry_mass * load / mass;
        let [x, y, z] = offset;
        let [a, b, c] = size.map(|s| s * s * dry_mass / 12.);
        let inertia = [
            b + c + mu * (y * y + z * z),
            a + c + mu * (x * x + z * z),
            a + b + mu * (x * x + y * y),
            -mu * x * y,
            -mu * x * z,
            -mu * y * z,
        ];
        Self {
            mass,
            center,
            inertia,
            port,
        }
    }

    pub fn packet(self, body: &Assembly, revision: u64) -> MeshMass {
        MeshMass {
            version: 1,
            name: name(body.id),
            incarnation: body.incarnation,
            shape_revision: body.shape_revision,
            material_revision: revision,
            after_tick: 0,
            mass: self.mass as f32,
            center: self.center.map(|x| x as f32),
            inertia: self.inertia.map(|x| x as f32),
            velocity: body.velocity,
            angular_velocity: body.angular_velocity,
        }
    }

    pub fn exchange(
        self,
        next: Self,
        body: &Assembly,
        revision: u64,
        incoming: Option<[f32; 3]>,
    ) -> Result<Exchange, Error> {
        let to_local = |v| rotate(body.rotation, v, true);
        let to_world = |v| rotate(body.rotation, v, false);
        let v = body.velocity.map(f64::from);
        let w = to_local(body.angular_velocity.map(f64::from));
        let r = sub(self.port, self.center);
        let dm = next.mass - self.mass;
        if (next.mass as f32).recip() == (self.mass as f32).recip() {
            return Err(Error::bad_argument(
                "Load change is below solver precision: combine more units into this transfer",
            ));
        }
        // Outgoing material has the velocity of the bearing point, including spin.
        let relative = incoming.map_or_else(|| cross(w, r), |u| to_local(sub(u.map(f64::from), v)));
        let dv = times(relative, dm / next.mass);
        let arm = sub(self.port, next.center);
        let angular = add(mul(self.inertia, w), times(cross(arm, relative), dm));
        let spin = solve(next.inertia, angular)?;
        let mut mass = next.packet(body, revision);
        mass.after_tick = body.solver_tick;
        mass.velocity = add(v, to_world(dv)).map(|x| x as f32);
        mass.angular_velocity = to_world(spin).map(|x| x as f32);
        mass.check().map_err(Error::bad_argument)?;
        // Positive projection loss stays separate from the game's thermal field.
        let loss = if incoming.is_some() {
            let donor = sub(relative, add(dv, cross(spin, arm)));
            let shell = add(dv, cross(spin, sub(self.center, next.center)));
            let dw = sub(w, spin);
            0.5 * (dm * dot(donor, donor)
                + self.mass * dot(shell, shell)
                + dot(dw, mul(self.inertia, dw)))
        } else {
            0.
        };
        Ok(Exchange {
            mass,
            point: add(body.position.map(f64::from), to_world(self.port)),
            velocity: add(v, to_world(relative)),
            loss,
        })
    }
}

pub(super) struct Exchange {
    pub mass: MeshMass,
    pub point: V,
    pub velocity: V,
    pub loss: f64,
}
