//! Walks a body along ways through a scene, in a world of its own with the
//! game's real physics: whether a doorway that was measured is one that
//! somebody gets through.

use crate::engine::{ActorId, Engine};
use crate::machines::trial::{Walker, drive, shapes, walker};
use crate::simulation::SimStep;
use bevy::prelude::*;
use blockloom_core::project::Project;
use blockloom_core::scene::Mode;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Seconds a stretch between two stops may take.
const PATIENCE: f32 = 8.0;
const NEAR: f32 = 0.15;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Way {
    pub name: String,
    /// Where its feet go, one after the other.
    pub stops: Vec<[f32; 3]>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Walked {
    pub name: String,
    pub through: bool,
    pub why: String,
    pub seconds: f32,
    /// The farthest its feet were over or under where they were to go.
    pub off: f32,
}

/// Walks each way with a fresh body. It takes a thread of its own, because a
/// running game keeps its bodies by thread.
pub fn walk(project: &Project, dir: Option<&Path>, ways: &[Way]) -> Result<Vec<Walked>, String> {
    let (project, ways) = (project.clone(), ways.to_vec());
    let dir = dir.map(Path::to_path_buf);
    std::thread::Builder::new()
        .name("walk".into())
        .stack_size(16 << 20)
        .spawn(move || {
            let each = ways
                .iter()
                .map(|way| one(project.clone(), dir.clone(), way));
            each.collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| format!("The walk couldn't begin: {e}"))?
        .join()
        .map_err(|_| "The walk broke off: play it by hand to see why".to_string())?
}

/// `blockloom-runtime --try-walk <pack file> <ways file> [project folder]`:
/// prints how each way went as one JSON line.
pub fn main(args: &[String]) -> i32 {
    let (Some(file), Some(ways)) = (args.get(2), args.get(3)) else {
        eprintln!("--try-walk needs a pack file and a file with ways");
        return 2;
    };
    let read = |file: &str| std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"));
    let walked = (|| {
        let pack = blockloom_core::pack::GamePack::from_json(&read(file)?, file)?;
        let ways: Vec<Way> = serde_json::from_str(&read(ways)?).map_err(|e| e.to_string())?;
        walk(&pack.project, args.get(4).map(Path::new), &ways)
    })();
    match walked {
        Ok(walked) => {
            println!("{}", serde_json::to_string(&walked).unwrap_or_default());
            i32::from(!walked.iter().all(|w| w.through))
        }
        Err(why) => {
            eprintln!("{why}");
            2
        }
    }
}

fn one(mut project: Project, dir: Option<PathBuf>, way: &Way) -> Result<Walked, String> {
    if project.world.mode != Mode::ThreeD {
        return Err("Only a 3D scene can be walked through: open one".into());
    }
    // It keeps its hands off the game's own saves.
    project.id = Project::starter("Walk", Mode::ThreeD).id;
    project.world.fixed_rate = 60.0;
    let start = *way
        .stops
        .first()
        .ok_or("A way needs a stop to start from")?;
    let id = walker(&mut project, start)?;
    shapes(&project, dir.as_deref())?;
    let up = project
        .actor(&id)
        .map_or(0.0, |a| a.placement().position[1] - start[1]);
    blockloom_core::value::register_blockloom_operators();
    let (_tx, rx) = std::sync::mpsc::channel();
    let mut engine = Engine::new(rx, Mode::ThreeD);
    engine.vm.load(&project);
    engine.project = project;
    (engine.project_dir, engine.cooks) = (dir, true);
    let mut app = crate::simulation::headless(engine, Mode::ThreeD, true);
    app.insert_resource(Walker::of(&id));
    app.add_systems(FixedUpdate, drive.in_set(SimStep::Scripts));
    app.update();
    let feet = |app: &App| {
        let entity = app.world().non_send::<Engine>().entities.get(&id).copied();
        let at = entity.and_then(|e| {
            app.world().get::<ActorId>(e)?;
            app.world().get::<Transform>(e)
        });
        at.map_or(Vec3::NAN, |t| t.translation - Vec3::Y * up)
    };
    let mut out = Walked {
        name: way.name.clone(),
        ..Walked::default()
    };
    let mut ticks = 0;
    // It comes to rest first, as it does for a player.
    for _ in 0..40 {
        app.update();
        ticks += 1;
    }
    for (n, stop) in way.stops.iter().enumerate() {
        let to = Vec3::from(*stop);
        app.world_mut().resource_mut::<Walker>().steer = Some(to);
        let mut there = false;
        for _ in 0..(PATIENCE * 60.0) as u32 {
            app.update();
            ticks += 1;
            let off = feet(&app) - to;
            if off.is_nan() || off.y < -3.0 {
                break;
            }
            there = off.with_y(0.0).length() < NEAR;
            if there {
                out.off = out.off.max(off.y.abs());
                break;
            }
        }
        if !there {
            let off = feet(&app) - to;
            out.why = if off.is_nan() || off.y < -1.0 {
                format!("it falls on the way to stop {}", n + 1)
            } else {
                let short = off.with_y(0.0).length();
                format!("it is stopped {short:.2} m short of stop {}", n + 1)
            };
            out.seconds = ticks as f32 / 60.0;
            return Ok(out);
        }
    }
    (out.through, out.seconds) = (true, ticks as f32 / 60.0);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::physics::spec::ColliderSpec;
    use blockloom_core::project::Actor;
    use blockloom_core::scene::Visual;

    fn slab(project: &mut Project, name: &str, at: [f32; 3], size: [f32; 3]) {
        let look = Visual::Cuboid {
            color: "#808080".into(),
            size,
        };
        let mut actor = Actor::new(name, look);
        actor.components.placement_mut().position = at;
        let library = project.physics.materials.clone();
        let scene = project.active_scene_mut();
        let id = scene.add_actor(actor);
        let collider = ColliderSpec::from_look();
        scene.add_collider(&id, collider, &library).unwrap();
    }

    #[test]
    fn a_body_gets_through_a_doorway_and_not_through_a_slit() {
        let mut project = Project::starter("Walk", Mode::ThreeD);
        project.active_scene_mut().actors.clear();
        slab(&mut project, "Floor", [0.0, -0.5, 0.0], [12.0, 1.0, 6.0]);
        // The stock body is a metre wide: a doorway of 1.3 at 0, and a slit
        // of 0.7 at 4.
        for (lo, hi) in [(-6.0, -0.65), (0.65, 3.65), (4.35, 6.0)] {
            let (at, wide) = ((lo + hi) / 2.0, hi - lo);
            slab(&mut project, "Wall", [at, 1.25, 0.0], [wide, 2.5, 0.2]);
        }
        let way = |name: &str, x: f32| Way {
            name: name.into(),
            stops: vec![[x, 0.0, 1.0], [x, 0.0, 0.0], [x, 0.0, -1.0]],
        };
        let ways = [way("Doorway", 0.0), way("Slit", 4.0)];
        let walked = walk(&project, None, &ways).unwrap();
        assert!(walked[0].through && walked[0].off < 0.1, "{walked:?}");
        assert!(!walked[1].through, "{walked:?}");
        assert!(walked[1].why.contains("short of stop"), "{walked:?}");
    }
}
