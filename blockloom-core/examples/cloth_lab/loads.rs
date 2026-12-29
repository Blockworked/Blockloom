//! Native profiler inputs with the same animated rail, lights and framing.
use super::*;
use std::path::Path;

fn animate(actor: &mut Actor, [x, y, _]: [f32; 3]) {
    // Drive rigid targets before Rapier sync. Parenting only moves a child after writeback.
    let body = [glide([x, y, 0.06]), glide([x, y, -0.06])]
        .into_iter()
        .map(Instruction::new)
        .collect();
    script(actor, vec![K::WhenStarted, K::Forever { body }]);
}

pub(super) fn build(out: &Path) -> Result<(), String> {
    std::fs::create_dir(out)
        .map_err(|e| format!("Cannot create {} ({e}): choose a new folder", out.display()))?;
    for (count, columns) in [(1, 1), (10, 5), (50, 10)] {
        for mode in ["empty", "flat", "rigid", "6", "10", "14"] {
            let name = format!("curtain-{count}-{mode}");
            let mut p = Project::starter(&name, Mode::ThreeD);
            p.physics.stamp();
            let library = p.physics.materials.clone();
            let scene = p.active_scene_mut();
            scene.actors.clear();
            let rows = count / columns;
            scene.world.fixed_rate = 60.;
            scene.world.gravity = [0., -9.81, 0.];
            scene.world.camera.position = [0., 0., 1.1 * columns as f32 + 0.6];
            scene.world.camera.look_at = [0.; 3];
            scene.world.background = "#101B2F".into();
            scene.world.lighting.light_direction = [1.8, 2.1, 3.6];
            scene.world.lighting.illuminance = 4200.;
            scene.world.lighting.ambient_brightness = 370.;
            scene.world.post.exposure_ev = 9.35;
            let mut rail = bare("Rail", [0.; 3]);
            animate(&mut rail, [0.; 3]);
            let target = scene.add_actor(rail);
            for i in 0..count {
                let x = (i % columns) as f32 - 0.5 * (columns - 1) as f32;
                let y = 0.5 * (rows - 1) as f32 - (i / columns) as f32;
                let pos = [1.25 * x, 1.25 * y, 0.];
                let name = format!("Sheet {i}");
                match mode {
                    "empty" => {}
                    "flat" | "rigid" => {
                        let mut plate = block(&name, "#3180CB", [0.95, 0.95, 0.01], pos);
                        if mode == "rigid" {
                            animate(&mut plate, pos);
                        }
                        let id = scene.add_actor(plate);
                        if mode == "rigid" {
                            scene.set_rigidbody(
                                &id,
                                RigidbodySpec {
                                    body_type: BodyType::Kinematic,
                                    ..Default::default()
                                },
                                &library,
                            )?;
                            scene.add_collider(&id, ColliderSpec::from_look(), &library)?;
                        }
                    }
                    _ => {
                        let side = mode.parse::<u32>().unwrap();
                        let mut surface = DeformableSurface {
                            target: target.clone(),
                            grid: [side; 2],
                            wind: [0., 0., 2.],
                            ..Default::default()
                        };
                        surface.pins = surface.top();
                        surface.validate()?;
                        let mut cloth = bare(&name, [pos[0], pos[1] + 0.475, 0.]);
                        cloth
                            .components
                            .insert(ActorComponent::DeformableSurface { surface });
                        scene.add_actor(cloth);
                    }
                }
            }
            if let Some(issue) = p.active_scene().physics_plan(&p.physics).errors().next() {
                return Err(issue.message.clone());
            }
            let path = out.join(format!("{name}.pack"));
            GamePack::new(p).write(&path)?;
            GamePack::read(&path)?;
            println!("{}", path.display());
        }
    }
    Ok(())
}
