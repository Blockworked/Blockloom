//! The last step from a voxel route to a safe world-space destination.
use super::{PLANS, Profile, feet};
use crate::{
    Value, World,
    grid::TILE,
    json,
    walk::{Cell, floor},
};

impl World {
    fn walk_covered(
        &mut self,
        here: Cell,
        next: Cell,
        height: i32,
        check: &mut impl FnMut(&Value) -> Option<Value>,
    ) -> bool {
        let lo = [0, 1, 2].map(|a| here[a].min(next[a]) - i32::from(a == 1));
        let mut hi = [0, 1, 2].map(|a| here[a].max(next[a]));
        hi[1] = (hi[1] + height - 1).min(self.grid.max()[1] - 1);
        let first = lo.map(|v| v.div_euclid(TILE));
        let last = hi.map(|v| v.div_euclid(TILE));
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    let tile = [x, y, z];
                    let page = tile.map(|v| v.div_euclid(crate::grid::SECTION / TILE));
                    if self.settings.streamed && !self.visible.contains(&page) {
                        return false;
                    }
                    if self.coverage.epoch != 0 {
                        if !self.coverage.ready(tile, (lo, hi), check) {
                            return false;
                        }
                    } else if self.pending.contains(&page) && self.solid {
                        return false;
                    }
                }
            }
        }
        true
    }

    pub(crate) fn walk_step(
        &mut self,
        actor: &str,
        from: [f64; 3],
        to: [f64; 3],
        height: Option<f64>,
        mut check: impl FnMut(&Value) -> Option<Value>,
    ) -> Value {
        let voxel = f64::from(self.voxel);
        let origin = self.origin.map(f64::from);
        let shift = self.shift.map(f64::from);
        let cell = |p: [f64; 3]| {
            [0, 1, 2].map(|a| {
                (((p[a] - origin[a]) / voxel + shift[a]).floor() as i32)
                    .clamp(i32::MIN + 64, i32::MAX - 64)
            })
        };
        let tall = height
            .filter(|h| h.is_finite() && *h > 0.0)
            .map_or(2, |h| ((h / voxel).ceil() as i32).clamp(1, 8));
        let profile = Profile {
            height: tall,
            ..Default::default()
        };
        let from = cell(from);
        let target = cell(to);
        let generation = self.lod_generation;
        let revision = self.grid.revision();
        let stop = |reason: &str| {
            json!({"route":false, "blocked":true,
            "reason":reason,"generation":generation,"revision":revision})
        };
        let Some(here) = feet(&self.grid, &profile, from) else {
            let under = [from[0], from[1] - 1, from[2]];
            if self.grid.contains(under) && !self.grid.resident_at(under) {
                return stop("unloaded");
            }
            // Keep ownership if a tile disappeared beneath a walking actor.
            if self.navigator.supported.get(actor).is_some_and(|p| {
                p[0] == from[0] && p[2] == from[2] && (p[1]..=p[1] + tall).contains(&from[1])
            }) {
                return stop("support");
            }
            self.navigator.supported.remove(actor);
            return json!({"route":false,"blocked":false});
        };
        let last = &mut self.navigator.supported;
        if last.len() >= PLANS && !last.contains_key(actor) {
            last.clear();
        }
        if let Some(position) = last.get_mut(actor) {
            *position = here;
        } else {
            last.insert(actor.to_owned(), here);
        }
        // A partial path can lead down a bank with no way back to a repaired bridge.
        let Some(step) = self
            .navigator
            .step(&mut self.grid, actor, from, target, tall)
            .filter(|step| step.reached)
        else {
            return stop("unreachable");
        };
        if !self.walk_covered(here, step.next, tall, &mut check) {
            return stop("collision");
        }
        let Some(depth) = floor(&self.grid, step.next) else {
            return stop("support");
        };
        let c = [0, 1, 2].map(|a| f64::from(step.next[a]) - shift[a]);
        json!({"route":true,"blocked":false,"reached":step.reached,
            "generation":generation,"revision":revision,"cell":step.next,
            "x":origin[0]+(c[0]+0.5)*voxel,
            "y":origin[1]+(c[1]-1.+f64::from(depth))*voxel,
            "z":origin[2]+(c[2]+0.5)*voxel})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Settings,
        shape::{Facing, Shape},
        subcell::Mask,
    };

    #[test]
    fn an_unreachable_bridge_does_not_send_a_walker_down_a_one_way_drop() {
        let mut w = World::new(&Settings {
            size: [64., 32., 64.],
            min_cell: [-32., 0., -32.],
            preset: "empty".into(),
            ..Default::default()
        })
        .unwrap();
        for x in -7i32..=7 {
            w.grid.set([x, 0, -3], 1);
            if x.abs() >= 6 {
                for z in -6..=-4 {
                    for y in 0..3 {
                        w.grid.set([x, y, z], 1);
                    }
                }
            }
            if x != 0 && x.abs() < 6 {
                w.grid.set([x, 2, -5], 1);
            }
        }
        let walk = |w: &mut World| {
            w.walk_step("courier", [-3.5, 3.5, -4.5], [5.5, 3.5, -4.5], None, |_| {
                None
            })
        };
        let first = walk(&mut w);
        assert_eq!(first["reason"], "unreachable", "{first}");
        for _ in 0..6 {
            assert_eq!(walk(&mut w), first);
        }
        assert_eq!(w.navigator.planned, 1);
        w.grid.set([0, 2, -5], 1);
        assert_eq!(walk(&mut w)["cell"], json!([-3, 3, -5]));
    }

    #[test]
    fn shifted_routes_use_the_centre_of_slabs_ramps_and_cut_cells() {
        let mut w = World::new(&Settings {
            size: [32.; 3],
            preset: "empty".into(),
            ..Default::default()
        })
        .unwrap();
        w.voxel = 0.5;
        w.origin = [3., 10., -4.];
        w.shift = [8, 0, 4];
        for x in 6..=12 {
            w.grid.set([x, 0, 4], 1);
        }
        let walk = |w: &mut World| {
            w.walk_step(
                "agent",
                [2.75, 10.75, -3.75],
                [4.25, 10.75, -3.75],
                Some(1.),
                |_| None,
            )
        };
        let tile = [8, 0, 4];
        for (shape, y) in [
            (Shape::Cube, 10.5),
            (Shape::Slab, 10.25),
            (Shape::Ramp(Facing::South), 10.25),
        ] {
            w.grid.set_shaped(tile, 1, shape);
            let step = walk(&mut w);
            assert_eq!(step["cell"], json!([8, 1, 4]), "{step}");
            assert_eq!(step["x"], 3.25);
            assert_eq!(step["z"], -3.75);
            assert!((step["y"].as_f64().unwrap() - y).abs() < 1e-6);
        }
        w.grid.set_shaped(tile, 1, Shape::Cube);
        let hole = Mask::block([2, 0, 2], [6, 8, 6]);
        w.grid.carve(tile, hole, None).unwrap();
        assert_eq!(walk(&mut w)["reason"], "unreachable");
        w.grid.fill(tile, hole, None).unwrap();
        assert_eq!(walk(&mut w)["route"], true);
        w.grid.set([7, 0, 4], 0);
        assert_eq!(walk(&mut w)["reason"], "support");
        let off = w.walk_step(
            "agent",
            [2.75, 20., -3.75],
            [4.25, 10.75, -3.75],
            None,
            |_| None,
        );
        assert_eq!(off["blocked"], false);
    }
}
