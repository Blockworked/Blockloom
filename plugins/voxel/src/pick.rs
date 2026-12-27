//! One resident-only pick for world cells and moving local grids.

use super::{
    Error, Surface, Value, World,
    assembly::Assembly,
    fracture::rotate,
    grid::{SECTION, TILE},
    json,
    ray::{SurfaceHit, SurfaceRay},
    ray_reach,
    registry::BlockModel,
    triple,
    water::Levels,
};

pub(super) mod details;
mod publication;
use publication::Path;

type Point = [f64; 3];
type Cell = [i32; 3];
const MAX_REACH: f64 = 1024.;

#[derive(Clone, Copy)]
struct Aim {
    origin: Point,
    direction: Point,
    reach: f64,
    fluids: bool,
    collision: bool,
    display: bool,
    assembly: Option<u64>,
}

impl Aim {
    fn parse(args: &Value, voxel: f32) -> Result<Self, Error> {
        let origin = triple(args, ["x", "y", "z"])?;
        let direction = triple(args, ["dx", "dy", "dz"])?;
        let len = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
        if len < 1e-12 {
            return Err(Error::bad_argument(
                "Zero ray direction: give a nonzero direction",
            ));
        }
        let reach = ray_reach(args)?;
        if reach <= 0. || reach > MAX_REACH * f64::from(voxel) {
            return Err(Error::bad_argument(
                "Invalid reach: use a positive distance of at most 1024 cells",
            ));
        }
        let flag = |key: &str| {
            if args[key].is_null() {
                Ok(false)
            } else {
                args[key].as_bool().ok_or_else(|| {
                    Error::bad_argument(format!("Invalid {key}: choose true or false"))
                })
            }
        };
        let assembly =
            match args.get("assembly") {
                None | Some(Value::Null) => None,
                Some(a) => Some(a.as_u64().filter(|id| *id > 0).ok_or_else(|| {
                    Error::bad_argument("Invalid assembly: give a positive body ID")
                })?),
            };
        Ok(Self {
            origin,
            direction: direction.map(|d| d / len),
            reach,
            fluids: flag("fluids")?,
            collision: flag("collision")?,
            display: flag("display")?,
            assembly,
        })
    }

    fn world_ray(&self, world: &World) -> Result<SurfaceRay, Error> {
        let voxel = f64::from(world.voxel);
        let at = [0, 1, 2].map(|a| {
            (self.origin[a] - f64::from(world.origin[a])) / voxel + f64::from(world.shift[a])
        });
        if at.iter().any(|v| v.abs() > f64::from(1 << 30) + MAX_REACH) {
            return Err(Error::bad_argument(
                "Origin outside the address range: move the ray closer to the world",
            ));
        }
        let shift = at.map(|v| v.floor() as i32);
        Ok(SurfaceRay {
            shift,
            origin: [0, 1, 2].map(|a| (at[a] - f64::from(shift[a])) as f32),
            dir: self.direction.map(|d| d as f32),
            reach: (self.reach / voxel) as f32,
        })
    }

    fn local_ray(&self, body: &Assembly, voxel: f32) -> SurfaceRay {
        let [x, y, z, w] = body.rotation;
        let inverse = [-x, -y, -z, w];
        let delta = [0, 1, 2].map(|a| (self.origin[a] - f64::from(body.position[a])) as f32);
        let offset = rotate(inverse, delta);
        SurfaceRay {
            shift: [0; 3],
            origin: [0, 1, 2].map(|a| (offset[a] + body.pivot[a]) / voxel),
            dir: rotate(inverse, self.direction.map(|d| d as f32)),
            reach: (self.reach / f64::from(voxel)) as f32,
        }
    }

    fn point(&self, distance: f64) -> Point {
        [0, 1, 2].map(|a| self.origin[a] + distance * self.direction[a])
    }
}

struct Target {
    hit: SurfaceHit,
    owner: Option<u64>,
    local: [f32; 3],
    host: crate::grid::Block,
}

impl Target {
    fn new(hit: SurfaceHit, ray: SurfaceRay, grid: &crate::Grid, owner: Option<u64>) -> Self {
        let local = [0, 1, 2].map(|a| {
            ray.origin[a] - (hit.cell[a] - ray.shift[a]) as f32 + hit.distance * ray.dir[a]
        });
        Self {
            hit,
            owner,
            local,
            host: grid.get(hit.cell),
        }
    }

    fn subcell(&self) -> Option<[u8; 3]> {
        if self.hit.fluid.is_some() {
            return self.hit.sub;
        }
        self.hit.sub.or_else(|| {
            Some([0, 1, 2].map(|a| {
                let p = self.local[a] - self.hit.normal[a] * 1e-4;
                (p * 8.).floor().clamp(0., 7.) as u8
            }))
        })
    }
}

fn empty(status: &str) -> Value {
    json!({"hit":false,"status":status,"distance":-1.})
}

impl World {
    /// Scene tools append cell edits. They cannot encode a moving reference frame.
    pub(super) fn tool_pick(&mut self, mut args: Value, place: bool) -> Result<Value, Error> {
        args["reach"] = json!(ray_reach(&args)?.min(MAX_REACH * f64::from(self.voxel)));
        let mut hit = self.surface_pick(&args, |_| None)?;
        if hit["hit"] != true {
            return Ok(hit);
        }
        if hit["space"] != "world" {
            return Err(Error::bad_argument(
                "Moving target: edit the body in its local grid",
            ));
        }
        let cell = super::parse_cell_array(&hit["cell"]).map_err(Error::new)?;
        let outline = |c: Cell| {
            let lo = [0, 1, 2].map(|i| {
                f64::from(self.origin[i]) + f64::from(c[i] - self.shift[i]) * f64::from(self.voxel)
            });
            let hi = lo.map(|v| v + f64::from(self.voxel));
            json!([lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]])
        };
        hit["cell_box"] = outline(cell);
        if let Ok(at) = super::parse_cell_array(&hit["placement_cell"]) {
            if place {
                if !self.grid.contains(at) {
                    return Ok(empty("outside"));
                }
                if !self.grid.resident_at(at) {
                    return Ok(empty("unloaded"));
                }
                if self.grid.get(at) != 0 {
                    return Ok(empty("occupied"));
                }
            }
            hit["before"] = json!(at);
            hit["before_box"] = outline(at);
        } else if place {
            return Ok(empty("no_placement_face"));
        }
        if !place
            && self
                .grid
                .contents(cell)
                .is_some_and(|c| c.water.is_some() || !c.parts.is_empty())
        {
            return Err(Error::bad_argument(
                "This cell contains parts or water: remove them before replacing the cell",
            ));
        }
        Ok(hit)
    }

    pub(super) fn surface_pick(
        &mut self,
        args: &Value,
        mut read: impl FnMut(&Value) -> Option<Value>,
    ) -> Result<Value, Error> {
        if self.surface == Surface::Smooth {
            return Err(Error::bad_argument(
                "Surface pick needs cubic cells: use the smooth world ray",
            ));
        }
        let aim = Aim::parse(args, self.voxel)?;
        if let Some(id) = aim.assembly
            && !self.assemblies.contains_key(&id)
        {
            return Ok(empty("missing"));
        }
        let ray = aim.world_ray(self)?;
        let levels = aim.fluids.then(|| Levels::new(&self.registry));
        let mut path = aim.display.then(Path::default);
        let world_hit = ray.trace(&self.grid, levels.as_ref(), |cell, distance| {
            if !self.grid.resident_at(cell) {
                return false;
            }
            if let Some(path) = &mut path {
                path.visit(cell, distance);
            }
            true
        });
        let mut nearest = world_hit
            .ok()
            .flatten()
            .map(|hit| Target::new(hit, ray, &self.grid, None));
        let mut limit = match world_hit {
            Ok(Some(hit)) => hit.distance,
            Err(blocked) => blocked.distance,
            Ok(None) => f32::INFINITY,
        };
        for body in self.assemblies.values() {
            let local = aim.local_ray(body, self.voxel);
            let Some(distance) = local.entry(body.grid.size) else {
                continue;
            };
            if let Some(path) = &mut path {
                path.body(body.id, distance);
            }
            let grid = body.restore(self)?;
            if let Some(hit) = local
                .resident(&grid, levels.as_ref())
                .map_err(|_| Error::new("Missing assembly data: reload the assembly"))?
                && hit.distance < limit
            {
                limit = hit.distance;
                nearest = Some(Target::new(hit, local, &grid, Some(body.id)));
            }
        }
        let mut display = Value::Null;
        if let Some(path) = path
            && (nearest.is_some() || world_hit.is_ok())
        {
            let owner = nearest.as_ref().and_then(|hit| hit.owner);
            display = path.check(self, owner, limit, &mut read);
            if display["status"] != "ready" || display["fixed"] != true {
                return Ok(json!({"status":"not_ready","hit":false,"distance":-1.,
                    "collision_ready":display["fixed"]==true,"display":display}));
            }
        }
        let Some(target) = nearest else {
            if let Err(blocked) = world_hit {
                let cell = blocked.cell;
                return Ok(
                    json!({"status":"unloaded","hit":false,"cell":cell,"space":"world",
                    "section":cell.map(|n|n.div_euclid(SECTION)),"distance":f64::from(blocked.distance)*f64::from(self.voxel)}),
                );
            }
            return Ok(empty("empty"));
        };
        if aim.assembly.is_some() && aim.assembly != target.owner {
            return Ok(empty("occluded"));
        }
        let hit = target.hit;
        let cell = hit.cell;
        let tile = cell.map(|c| c.div_euclid(TILE));
        let section = cell.map(|c| c.div_euclid(SECTION));
        let body = target.owner.and_then(|id| self.assemblies.get(&id));
        let (fixed, collision) = if let Some(body) = body {
            let epoch = self.coverage.epoch;
            let request = json!({"group":crate::assembly::name(body.id),"epoch":epoch,"incarnation":body.incarnation,
                "revision":body.shape_revision,"count":1});
            let receipt = (epoch != 0)
                .then(|| read(&request))
                .flatten()
                .unwrap_or_default();
            (body.installed(&request, &receipt, self.voxel), receipt)
        } else {
            let ready =
                self.coverage.epoch != 0 && self.coverage.ready(tile, (cell, cell), &mut read);
            (ready, self.coverage.status(tile))
        };
        let distance = f64::from(hit.distance) * f64::from(self.voxel);
        let normal = body.map_or(hit.normal, |b| rotate(b.rotation, hit.normal));
        let defined=self.registry.get(target.host).and_then(|def| match &def.model {
            BlockModel::Solid(binding)=>Some(json!({"id":binding.recipe().id,"revision":binding.recipe().revision,"facing":binding.facing})),
            _=>None,
        });
        let fluid=hit.fluid.map(|v|json!({"family":v.family,"level":v.level,"source":v.level==Some(0),"source_id":if v.level==Some(0) && body.is_none(){self.grid.source_id(cell)}else{None},"pocket":v.level.is_none()}));
        let kind = if hit.part.is_some() {
            "part"
        } else if fluid.is_some() {
            "fluid"
        } else {
            "solid"
        };
        let place = hit
            .placement_face
            .map(|d| [0, 1, 2].map(|a| cell[a] + d[a]));
        let revision = body.map_or(self.grid.revision(), |b| b.shape_revision);
        let mut version = body.map_or_else(
            || {
                json!({"generation":self.lod_generation,"epoch":self.coverage.epoch,
            "revision":revision,"incarnation":null})
            },
            |b| b.version(self),
        );
        version["contents"] = json!(hit.contents_revision);
        let ready = !(aim.collision || aim.display) || fixed;
        let mut request = json!({"x":aim.origin[0],"y":aim.origin[1],"z":aim.origin[2],
            "reach":aim.reach,"fluids":aim.fluids,"collision":aim.collision,"assembly":aim.assembly});
        for key in ["dx", "dy", "dz"] {
            request[key] = args[key].clone();
        }
        if aim.display {
            request["display"] = json!(true);
        }
        let mut answer = json!({"status":if ready {"hit"}else{"not_ready"},"hit":ready,
            "kind":kind,"cell":cell,"tile":tile,"section":section,
            "space":if body.is_some() {"assembly"} else {"world"},"assembly":target.owner,
            "pose":body.map(Assembly::pose_stamp),
            "distance":distance,"point":aim.point(distance),"cell_point":target.local,
            "normal":normal,"local_normal":hit.normal,"placement_face":hit.placement_face,"placement_cell":place,
            "subcell":target.subcell(),"part":hit.part,"fluid":fluid,"shape":hit.shape.name(),"model":defined,
            "material":hit.material,"block":self.registry.get(hit.material).map(|b|&b.name),"host_material":target.host,
            "version":version,"collision_ready":fixed,"collision":collision,
            "request":request});
        if aim.display {
            answer["display"] = display;
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Settings, Shape,
        assembly::{self, Authority},
    };

    mod publication;

    fn world() -> World {
        let mut world = World::new(&Settings {
            preset: "empty".into(),
            size: [64., 16., 16.],
            min_cell: [-32., 0., 0.],
            blocks: vec![
                include_str!("../samples/signed-dock/assets/blocks/corner.blockdef").into(),
            ],
            ..Settings::default()
        })
        .unwrap();
        world.generate("empty", 0).unwrap();
        world
    }

    fn cast(world: &mut World, ray: &Value) -> Value {
        world.surface_pick(ray, |_| None).unwrap()
    }

    #[test]
    fn editor_brush_follows_the_hit_and_preserves_partially_filled_neighbours() {
        let mut world = world();
        world.grid.set([-1, 1, 1], 1);
        world.grid.set_shaped([0, 1, 1], 1, Shape::Slab);
        let across = json!({"x":2.25,"y":1.75,"z":1.5,"dx":-1,"dy":0,"dz":0});
        let far = world.tool_pick(across.clone(), false).unwrap();
        assert_eq!(far["cell"], json!([-1, 1, 1]));
        assert_eq!(far["cell_box"], json!([-1., 1., 1., 0., 2., 2.]));
        assert_eq!(world.tool_pick(across, true).unwrap()["status"], "occupied");
        let mut down = json!({"x":0.5,"y":4.,"z":1.5,"dx":0,"dy":-1,"dz":0});
        assert_eq!(
            world.tool_pick(down.clone(), true).unwrap()["status"],
            "no_placement_face"
        );
        down["x"] = json!(-0.5);
        let top = world.tool_pick(down, true).unwrap();
        assert_eq!(top["before"], json!([-1, 2, 1]));
        assert_eq!(top["before_box"], json!([-1., 2., 1., 0., 3., 2.]));
    }

    #[test]
    fn signed_model_pick_has_separate_inset_cell_and_placement_guidance() {
        let mut world = world();
        world.origin = [10., -5., -1.];
        world.voxel = 0.5;
        world.grid.set([-1, 1, 2], 40);
        let mut ray = json!({"x":9.75,"y":-3,"z":0.25,"dx":0,"dy":-7,"dz":0});
        let recess = cast(&mut world, &ray);
        assert_eq!(recess["status"], "hit");
        assert_eq!(
            recess["model"],
            json!({"id":"dock:corner","revision":1,"facing":"south"})
        );
        assert_eq!(recess["cell"], json!([-1, 1, 2]));
        assert_eq!(recess["tile"], json!([-1, 0, 0]));
        assert_eq!(recess["section"], json!([-1, 0, 0]));
        assert_eq!(recess["normal"], json!([0., 1., 0.]));
        assert_eq!(recess["point"], json!([9.75, -4.375, 0.25]));
        assert_eq!(recess["subcell"], json!([4, 1, 4]));
        assert_eq!(recess["placement_cell"], Value::Null);
        ray["x"] = json!(9.5625);
        let wall = cast(&mut world, &ray);
        assert_eq!(wall["placement_cell"], json!([-1, 2, 2]));
        assert_eq!(wall["distance"], 1.);
        ray["reach"] = json!(0.75);
        assert_eq!(cast(&mut world, &ray)["status"], "empty");
    }

    #[test]
    fn every_outer_face_chooses_the_adjacent_cell_and_the_inside_eighth() {
        let mut world = world();
        let cell = [-1, 3, 2];
        world.grid.set(cell, 1);
        for a in 0..3 {
            for sign in [-1, 1] {
                let mut normal = [0; 3];
                normal[a] = sign;
                let [x, y, z] = [0, 1, 2].map(|i| f64::from(cell[i] + 2 * normal[i]) + 0.5);
                let [dx, dy, dz] = normal.map(|n| -n);
                let hit = cast(
                    &mut world,
                    &json!({ "x":x,"y":y,"z":z,"dx":dx,"dy":dy,"dz":dz }),
                );
                assert_eq!(hit["placement_face"], json!(normal));
                assert_eq!(
                    hit["placement_cell"],
                    json!([0, 1, 2].map(|i| cell[i] + normal[i]))
                );
                assert_eq!(hit["subcell"][a], if sign < 0 { 0 } else { 7 });
            }
        }
    }

    #[test]
    fn a_moving_subject_has_local_placement_and_a_world_normal() {
        let mut world = world();
        world.grid.set_shaped([0, 1, 0], 1, Shape::Slab);
        assembly::assemble(
            &mut world,
            [0, 1, 0],
            [0, 1, 0],
            "deck",
            Authority::Kinematic,
        )
        .unwrap();
        assembly::place(&mut world, 1, [0.5, 1., 3.5], 90.).unwrap();
        world.grid.set([0, 1, 6], 5);
        let mut ray = json!({"x":0.5,"y":1.25,"z":1.25,"dx":0,"dy":0,"dz":1});
        let deck = cast(&mut world, &ray);
        assert_eq!(deck["space"], "assembly");
        assert_eq!(deck["cell"], json!([0, 0, 0]));
        assert_eq!(deck["placement_cell"], json!([1, 0, 0]));
        assert!(deck["normal"][2].as_f64().unwrap() < -0.999);
        assert!((deck["point"][2].as_f64().unwrap() - 3.).abs() < 1e-5);
        assert_eq!(deck["version"]["incarnation"], 1);
        ray["y"] = json!(1.75);
        assert_eq!(cast(&mut world, &ray)["cell"], json!([0, 1, 6]));
        ray["assembly"] = json!(1);
        assert_eq!(cast(&mut world, &ray)["status"], "occluded");
        ray["assembly"] = json!(2);
        assert_eq!(cast(&mut world, &ray)["status"], "missing");
        ray["y"] = json!(1.25);
        ray["assembly"] = json!(1);
        world.grid.set([0, 1, 2], 1);
        assert_eq!(cast(&mut world, &ray)["status"], "occluded");
    }

    #[test]
    fn required_coverage_rejects_stale_physics_and_unloaded_data() {
        let mut world = world();
        let ray = json!({"x":0.5,"y":4,"z":0.5,"dx":0,"dy":-1,"dz":0,"collision":true});
        world.grid.stream("empty", 1);
        assert_eq!(cast(&mut world, &ray)["status"], "unloaded");
        assert_eq!(world.grid.resident_pages(), 0);
        world.grid.load_page([0; 3]);
        world.grid.set([0, 1, 0], 1);
        assert_eq!(cast(&mut world, &ray)["status"], "not_ready");
        world.coverage.epoch = 8;
        world.coverage.submit([0; 3], 0, world.grid.revision());
        world.coverage.member([0; 3], 0, true);
        let pick = |world: &mut World, epoch| {
            world.surface_pick(&ray,|request|Some(json!({
            "ready":true, "group":request["group"], "revision":request["revision"], "tick":5, "epoch":epoch
        }))).unwrap()
        };
        assert_eq!(pick(&mut world, 7)["status"], "not_ready");
        assert_eq!(pick(&mut world, 8)["status"], "hit");
        world.grid.set_shaped([0, 1, 0], 1, Shape::Slab);
        world.coverage.invalidate(
            &[([0; 3], 1)],
            Some(([0, 1, 0], [0, 1, 0])),
            None,
            world.grid.revision(),
        );
        assert_eq!(pick(&mut world, 8)["status"], "not_ready");
    }
}
