//! The `navigate to` block, as the desktop runs it: one step a fixed step
//! along a navmesh baked from the scene's static solids, or straight at the
//! target when no route or mesh exists.

use blockloom_core::nav;
use blockloom_core::project::Project;
use blockloom_core::scene::{BodyKind, Mode, Visual};

#[derive(Default)]
pub struct Nav {
    mesh: Option<polyanya::Mesh>,
    /// The static solids the mesh was baked from; `None` before any bake.
    baked: Option<Vec<(String, [f32; 3], Visual)>>,
}

impl Nav {
    /// Forgets the mesh, so the next step bakes the scene it is in.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Rebakes when a static solid with a look moved, changed or went away.
    fn sync(&mut self, project: &Project) {
        let mut statics: Vec<_> = project
            .actors
            .iter()
            .filter(|a| a.physics().body == BodyKind::Static && a.components.contains("Body"))
            .filter_map(|a| Some((a.id.clone(), a.placement().position, a.visual()?.clone())))
            .collect();
        statics.sort_by(|a, b| a.0.cmp(&b.0));
        if self.baked.as_ref() == Some(&statics) {
            return;
        }
        let mut copy = project.clone();
        copy.actors.retain(|a| statics.iter().any(|s| s.0 == a.id));
        self.mesh = nav::build_mesh(&copy, nav::DEFAULT_AGENT_RADIUS).ok();
        self.baked = Some(statics);
    }

    /// Where `from` moves this step on its way to `target` at `speed` units a
    /// second, and whether it crossed a link (which jumps there outright).
    pub fn step(
        &mut self,
        project: &Project,
        from3: [f32; 3],
        target: [f32; 3],
        speed: f32,
        dt: f32,
    ) -> ([f32; 3], bool) {
        self.sync(project);
        let mode = project.world.mode;
        let from = nav::plane_coords(mode, from3);
        let to = nav::plane_coords(mode, target);
        let max_step = speed.max(0.) * dt;
        let settings = &project.world.navigation;
        // Actors without a brain walk on layer 1, as on the desktop.
        let route = self
            .mesh
            .as_ref()
            .and_then(|mesh| nav::find_route(mesh, from, to, settings, 1));
        let (next, linked) = match route {
            Some(path) => nav::next_route_step(&path, from, max_step, settings, 1),
            None => (nav::next_step(&[to], from, max_step), false),
        };
        let at = match mode {
            Mode::TwoD => [next[0], next[1], from3[2]],
            Mode::ThreeD => [next[0], from3[1], next[1]],
        };
        (at, linked)
    }
}
