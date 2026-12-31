//! Authored controls using the same surface books that Studio edits.
mod captions;
mod setting;
#[cfg(test)]
mod tests;
use super::{
    Result, encounter, history,
    keywing::{self, *},
    marsh, play,
    recipe::Pair,
    rig::{self, Plan},
};
use blockloom_core::{
    blocks::InstructionKind as K,
    components::{ActorComponent, CameraAttach, CameraView},
    creature_kit::{
        Function,
        Profile::{self, *},
        Rig,
        surface::{self, Book, Change},
    },
    pack::GamePack,
    project::{Actor, Project},
    scene::{Axis, Mode},
};
use serde_json::{Value, json};
use std::{fs, path::Path, time::Instant};

fn flight(profile: Profile, original: bool, blocked: bool) -> Result<(Project, Rig, Value)> {
    let mut bird = Bird::authored(profile);
    if blocked {
        bird.load = 9;
    }
    let mut clip = keywing::compile(&bird)?;
    // Both references use the same 106.25 cm aperture. The negative load is 112.5 cm.
    let gate = Port { gap: 4.25 };
    let mut angles = encounter::Angles::new();
    let mut turn = |name: &str, axis, value: f32| {
        angles
            .entry(name.into())
            .or_insert_with(|| (axis, vec![]))
            .1
            .push(value)
    };
    if !original {
        // The curved jaws pivot about the same hinge as the contact pads.
        for (t, parts) in clip.iter_mut().enumerate() {
            parts.retain(|p| {
                p.kind != Function::Limb && !matches!(p.key.as_str(), "tail.1" | "tail.2" | "bib")
            });
            // Draw in the bill before entering the aperture. Only the hinge closes the last gap.
            let approach = (t as f32 / 38.).min(1.);
            let advance = approach * approach * (3. - 2. * approach);
            // Clear the handle horizontally, then drop back to hovering height.
            let ease = |a: usize, b: usize| {
                let u = ((t as f32 - a as f32) / (b - a) as f32).clamp(0., 1.);
                u * u * (3. - 2. * u)
            };
            let clear = 2.1 * (ease(245, 268) - ease(270, 300));
            for p in &mut *parts {
                if p.kind != Function::Cargo {
                    p.at.x -= 3. * (1. - advance) + clear;
                }
            }
            let fold = (t as f32 / 12.).min(1.);
            let opening = if t > RELEASE { 1.9 } else { 1.9 - 1.58 * fold };
            let at = |key: &str| parts.iter().find(|p| p.key == key).unwrap().at;
            let hinge = at("jaw");
            let flap = at("wing").y - at("breast").y;
            let root = at("breast");
            for (name, sign) in [("upper.tip", 1.), ("lower.tip", -1.)] {
                let p = parts.iter_mut().find(|p| p.key == name).unwrap();
                let pivot = hinge + glam::Vec3::Y * sign;
                let angle = (p.at.y - pivot.y).atan2(p.at.x - pivot.x) * opening;
                p.at = pivot + glam::Vec3::new(angle.cos(), angle.sin(), 0.) * bird.bill as f32;
                turn(name, Axis::Z, angle.to_degrees());
            }
            let ramp = |start: usize| ((t as f32 - start as f32) / 9.).clamp(0., 1.);
            let flare = ramp(CALL - 4) - ramp(QUIET - 5);
            turn("crest", Axis::Z, -31. * flare);
            for p in parts.iter_mut() {
                if p.key == "crest" {
                    p.at.y = hinge.y + 2.25 + flare * 0.75;
                }
                if p.kind == Function::Wing {
                    p.at.y = root.y + 0.48 + 0.33 * flap;
                    if profile == Planar {
                        turn(&p.key, Axis::Z, -13. * flap);
                    } else {
                        turn(
                            &p.key,
                            Axis::X,
                            if p.key == "wing" {
                                -24. * flap
                            } else {
                                24. * flap
                            },
                        );
                    }
                }
            }
            if profile == Cubic {
                // Seat intersecting grids on distinct planes. Move the rigid actors, including collision.
                for p in parts.iter_mut() {
                    let step = match p.key.as_str() {
                        "breast" => -1.,
                        "tail" => -2.,
                        "head" => 1.,
                        "crest" => 2.,
                        "eye" | "iris" => 3.,
                        _ => continue,
                    };
                    p.at += glam::Vec3::splat(step / 64.);
                }
            }
            if profile != Planar {
                for key in ["eye", "iris"] {
                    let mut other = parts.iter().find(|p| p.key == key).unwrap().clone();
                    other.key = format!("far.{key}");
                    other.at.z = -other.at.z;
                    other.socket = Some(if key == "eye" { "head" } else { "far.eye" });
                    parts.push(other);
                }
            }
        }
    }
    let (mut game, mut rig) = encounter::articulated(&bird, &clip, &gate, false, &angles)?;
    if !original {
        // The stencil is intrinsic to the painted wing. Leave no free-floating badge.
        let old = rig.roles.remove("badge").unwrap();
        game.actors.retain(|a| a.id != old.actor);
        rig.motion = if profile == Cubic {
            "hinged-grid.v2"
        } else {
            "hinged-flight.v1"
        }
        .into();
        for role in rig.roles.values_mut() {
            if role.function != Function::Cargo {
                role.cells = None
            }
        }
    }
    game.name = format!(
        "Keywing {}",
        if original {
            "control"
        } else {
            match profile {
                Smooth => "cliff",
                Cubic => "grid",
                _ => "paper",
            }
        }
    );
    Ok((game, rig, serde_json::to_value(&bird)?))
}

fn crossing(original: bool) -> Result<(Project, Rig, Value)> {
    let controls = Pair::controls();
    let mut path = rig::walk(Plan::Crawler, &controls.crawler)?;
    let habitat = marsh::habitat();
    marsh::qualify(Plan::Crawler, &path, &habitat)?;
    if !original {
        // The new shell carries its markings in the atlas. Only actual parts get travel checks.
        for pose in &mut path {
            pose.retain(|p| !p.role.starts_with("Mark "));
        }
    }
    let mut sockets = std::collections::BTreeMap::new();
    let mut joints = std::collections::BTreeMap::new();
    if !original {
        for side in ["Near", "Far"] {
            for row in ["Front", "Mid", "Rear"] {
                let mut socket = "Hull".to_owned();
                for label in ["Upper 0", "Upper 1", "Shin 0", "Shin 1", "Toe"] {
                    let key = format!("{side} {row} {label}");
                    if socket != "Hull" {
                        joints.insert(socket.clone(), key.clone());
                    }
                    sockets.insert(key.clone(), socket);
                    socket = key;
                }
            }
        }
    }
    let mut game = play::directed(&[(Plan::Crawler, path)], &habitat, false, &joints)?;
    let mut rig = play::bindings(&game)?.remove(0);
    if !original {
        rig.motion = "two-bone-plates.v1".into();
        for (key, socket) in sockets {
            rig.roles
                .get_mut(&key)
                .ok_or_else(|| format!("Missing {key}: use the reference stride"))?
                .socket = Some(socket);
        }
        for i in 0..2 {
            rig.roles.get_mut(&format!("Eye {i}")).unwrap().socket = Some("Snout".into());
            rig.roles.get_mut(&format!("Pupil {i}")).unwrap().socket = Some(format!("Eye {i}"));
        }
    }
    game.name = if original {
        "Crawler control"
    } else {
        "Reef crawler"
    }
    .into();
    game.world.camera.position = [0., 1.25, 5.2];
    game.world.camera.look_at = [0., 0.29, 1.];
    Ok((game, rig, serde_json::to_value(&controls)?))
}

fn polish(game: &mut Project, rig: &Rig) -> Result<()> {
    let flat = rig.profile == Planar;
    let walker = rig.profile == Blocks;
    if !walker {
        game.world.camera.position = if flat { [0.; 3] } else { [-1.48, 0.36, 4.38] };
        game.world.camera.look_at = [-1.48, 0., 0.];
        if flat {
            game.world.camera.position[0] = -40.;
        }
        game.world.camera.zoom = 1.11;
    }
    game.world.lighting.light_direction = [2., 4., 3.];
    game.world.lighting.illuminance = 6200.;
    game.world.lighting.ambient_brightness = 670.;
    game.world.post.exposure_ev = 9.4;
    game.normalize();
    Ok(())
}

/// Presentation-only copies. Never use these for a functional verdict.
fn display(game: &mut Project, rig: &Rig, view: &str) -> Result<()> {
    if matches!(view, "play" | "far") {
        if view == "far" {
            game.world.camera.position[2] *= 1.75;
            game.world.camera.zoom *= 0.52;
        }
        return Ok(());
    }
    if !matches!(
        view,
        "still" | "orbit" | "portrait" | "lod" | "signal" | "ink"
    ) {
        return Err(
            "Unknown camera: choose play, far, still, portrait, orbit, signal, ink or lod".into(),
        );
    }
    let flat = rig.profile == Planar;
    let walk = rig.profile == Blocks;
    let focus = if walk { "Hull" } else { "breast" };
    let centre = glam::Vec3::from(
        game.actor(&rig.roles[focus].actor)
            .unwrap()
            .placement()
            .position,
    );
    let mut centre = centre
        + if walk {
            glam::Vec3::new(0., 0.025, 0.)
        } else if flat {
            glam::Vec3::new(1., -3., 0.)
        } else {
            glam::Vec3::new(0., -0.12, 0.)
        };
    if view == "orbit" && !walk {
        centre.y -= 0.20;
    }
    let mut radius = if walk { 1.58 } else { 3.43 };
    if view == "portrait" {
        centre += if walk {
            glam::Vec3::new(0.14, 0.04, 0.)
        } else if flat {
            glam::Vec3::new(31., 5., 0.)
        } else {
            glam::Vec3::new(0.31, 0.05, 0.)
        };
        radius *= 0.6;
    }
    game.actors.retain(|a| {
        rig.roles
            .values()
            .any(|r| a.id == r.actor && r.function != Function::Cargo)
    });
    for a in &mut game.actors {
        if view == "signal" {
            for (i, name) in ["X", "Y", "Z", "Pitch", "Yaw", "Roll"].iter().enumerate() {
                if let Some(blockloom_core::blocks::ListItem::Number(v)) = a
                    .graph
                    .lists
                    .iter()
                    .find(|l| &l.name == name)
                    .and_then(|l| l.items.get(CALL + 10))
                    .cloned()
                {
                    let at = a.components.placement_mut();
                    if i < 3 {
                        at.position[i] = v as f32;
                    } else {
                        at.rotation[i - 3] = v as f32;
                    }
                }
            }
        }
        a.graph = Default::default();
    }
    if view == "ink" {
        game.world.lighting.illuminance = 0.;
        game.world.lighting.ambient_brightness = 0.;
    }
    game.world.background = "#b8c0c2".into();
    game.world.camera.look_at = centre.to_array();
    game.world.camera.position = if flat {
        centre.truncate().extend(0.).to_array()
    } else {
        (centre + glam::Vec3::new(0., if walk { 0.5 } else { 0.29 }, radius)).to_array()
    };
    if flat {
        game.world.camera.zoom = if view == "portrait" { 3.4 } else { 1.6 };
    }
    if matches!(view, "orbit" | "lod") {
        if flat {
            return Err("Planar scenes have no orbit: use still".into());
        }
        let mut camera = Actor::blank("Turntable", Mode::ThreeD);
        camera.components.remove("Look");
        camera.components.placement_mut().position = centre.to_array();
        camera.components.insert(ActorComponent::Camera {
            camera: CameraAttach {
                view: CameraView::ThirdPerson,
                distance: radius * 1.57,
                pitch: if view == "lod" {
                    0.
                } else if walk {
                    18.
                } else {
                    11.
                },
                offset: [0.; 3],
                fov: 45.,
            },
        });
        let pause = |t: f32| K::Wait {
            duration: play::n(t),
        };
        let mut ops = vec![K::WhenStarted, pause(1.)];
        if view == "lod" {
            let travel = |z: f32, t: f32| K::Glide {
                seconds: play::n(t),
                x: play::n(centre.x),
                y: play::n(centre.y),
                z: play::n(centre.z + z),
                easing: Default::default(),
            };
            ops.extend([
                travel(11., 1.3),
                pause(0.6),
                travel(260., 2.6),
                pause(0.6),
                travel(11., 2.6),
                pause(0.6),
                travel(0., 1.3),
            ]);
        } else {
            ops.push(K::Repeat {
                count: play::n(360.),
                body: play::body(vec![K::Turn {
                    axis: Axis::Y,
                    degrees: play::n(1.),
                }]),
            });
        }
        play::strand(&mut camera, ops);
        game.add_actor(camera);
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<()> {
    let [source, output, view, options @ ..] = args else {
        return Err("Missing study: supply a surface book, new directory and camera".into());
    };
    if options
        .iter()
        .any(|v| !matches!(v.as_str(), "bare" | "control" | "blocked") && v.parse::<u32>().is_err())
        || options.iter().filter(|v| v.parse::<u32>().is_ok()).count() > 1
    {
        return Err(
            "Unknown variant: choose one numeric seed and optional bare, control or blocked".into(),
        );
    }
    let dir = Path::new(output);
    let mut book: Book = serde_json::from_slice(&fs::read(source)?)?;
    let original = options.iter().any(|v| v == "control");
    let blocked = options.iter().any(|v| v == "blocked");
    if (blocked && book.profile == Blocks)
        || (original && options.iter().any(|v| v.parse::<u32>().is_ok()))
    {
        return Err(
            "Incompatible options: use a keywing for the oversize load or a revised book for seeds"
                .into(),
        );
    }
    let setup = Instant::now();
    let (mut game, rig, recipe) = if book.profile == Blocks {
        crossing(original)?
    } else {
        flight(book.profile, original, blocked)?
    };
    polish(&mut game, &rig)?;
    println!("{}", json!({"setup_us":setup.elapsed().as_micros()}));
    if !original {
        for id in &mut book.obstacles {
            let wall = game
                .actors
                .iter()
                .find(|a| a.name == *id)
                .ok_or_else(|| format!("Missing {id}: restore the habitat"))?;
            *id = wall.id.clone();
        }
        let start = Instant::now();
        for option in options {
            if let Ok(seed) = option.parse::<u32>() {
                let target = if book.profile == Blocks {
                    "Mantle"
                } else {
                    "wing"
                };
                book = book.propose(target, seed, Change::Both)?;
            }
        }
        if view == "ink" {
            for p in book.parts.values_mut() {
                for m in &mut p.materials {
                    m.base = [0; 3];
                    m.edge = [0; 3];
                    m.roughness = 100;
                }
                if let Some(m) = &mut p.stencil {
                    m.ink = [0; 3];
                }
            }
        }
        let draw = start.elapsed();
        let result = book.bake(&game, &rig);
        let compute = start.elapsed() - draw;
        println!(
            "{}",
            json!({"generation_us":draw.as_micros(),"bake_and_check_us":compute.as_micros()})
        );
        let built = result?;
        fs::create_dir(dir)?;
        built.write(&book, dir)?;
        surface::verify(dir, &built.project, &rig, &book)?;
        if !built.cells.is_empty() {
            fs::write(dir.join("cells.json"), serde_json::to_vec(&built.cells)?)?;
        }
        println!("{}", json!({"metrics":built.metrics}));
        game = built.project;
    } else {
        fs::create_dir(dir)?;
    }
    if matches!(view.as_str(), "play" | "far") && !options.iter().any(|s| s == "bare") {
        setting::dress(&mut game, rig.profile, dir, Path::new(source))?;
        if rig.profile != Blocks {
            captions::attach(&mut game, &rig, original);
        }
    }
    display(&mut game, &rig, view)?;
    fs::write(dir.join("recipe.json"), serde_json::to_vec_pretty(&recipe)?)?;
    GamePack::new(game).write(&dir.join("game.pack"))?;
    history::seal(dir, None, &serde_json::to_string_pretty(&rig)?)?;
    Ok(())
}
