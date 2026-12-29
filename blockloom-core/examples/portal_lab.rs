//! Create new, editable GPUI projects and matching native play fixtures.
//! cargo run -p blockloom-core --example portal_lab -- /tmp/portal-lab
//! target/debug/blockloom-runtime --play /tmp/portal-lab/relay/game.pack
//! target/debug/blockloom-runtime --play /tmp/portal-lab/rider/game.pack
//! target/debug/blockloom-runtime --play /tmp/portal-lab/sweep/game.pack
//!
//! Relay: D sends the 2 kg crate. Wait for both crates to stop, then A
//! retracts the paddle. S sends both back and W retracts. Keys 1 to 3
//! switch between the overview and the two ends of the 37 degree turn.
//! Rider: E starts the deck and times a jump. Keep movement keys released
//! to coast through the opening. Hold S for half a second and press Q to return.
//! Sweep: H holds the next catch. R resumes timed returns. Keys 1 to 3
//! select the overview, moving gate or catcher.
//! Banner: E feeds the pennant, fires the far probe and launches the rider.
//! Walk back onto the deck with S, then use Q to release the cloth and return.

#[path = "portal_lab/banner.rs"]
mod banner;
#[path = "portal_lab/sweep.rs"]
mod sweep;

use blockloom_core::{
    blocks::{Instruction, InstructionKind as K, Strand},
    components::ActorComponent,
    pack::GamePack,
    physics::{
        BodyType, ColliderSpec, Interpolation, MassSource, RigidbodySpec, motor::MotorAction,
        presets::PlayerPreset, sample,
    },
    project::{self, Actor, Project},
    scene::{Mode, Visual},
    tilemap::{ContinuousPortal, RoomDoorway3, RoomFace, RoomSpec},
    ui::{UiAnchor, UiProp},
    value::Value,
};
use glam::{Quat, Vec3};
use std::path::PathBuf;

fn main() -> Result<(), String> {
    let out = std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("BLOCKLOOM_PORTAL_FIXTURES"))
        .map(PathBuf::from)
        .ok_or("Missing destination: give a new directory for the demo packs")?;
    blockloom_core::init();
    let games = [
        ("relay", relay()?),
        ("rider", rider(false)?),
        ("banner", rider(true)?),
        ("sweep", sweep::project()?),
    ];
    std::fs::create_dir(&out)
        .map_err(|e| format!("Cannot create {} ({e}): choose a new folder", out.display()))?;
    for (name, project) in games {
        let dir = out.join(name);
        std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let source = project::create_project(&project, &dir)?;
        let editable = project::read_project_dir(&source)?;
        let file = dir.join("game.pack");
        GamePack::new(project).write(&file)?;
        let loaded = GamePack::read(&file)?.project;
        if loaded.id != editable.id
            || loaded.name != editable.name
            || loaded.default_scene != editable.default_scene
            || loaded.active_scene != editable.active_scene
            || loaded.physics != editable.physics
            || loaded.settings != editable.settings
            || loaded.scenes != editable.scenes
        {
            return Err(format!(
                "{name} project and pack disagree: check their saved scenes and settings"
            ));
        }
        let plan = loaded.active_scene().physics_plan(&loaded.physics);
        if let Some(issue) = plan.errors().next() {
            return Err(issue.message.clone());
        }
        println!("{}  {}", loaded.name, file.display());
        println!("GPUI  {}", project::project_file(&source).display());
    }
    Ok(())
}

fn script(actor: &mut Actor, steps: Vec<K>) {
    actor.graph.push_strand(Strand::with_instructions(
        actor.graph.strands.len() as i32 * 440,
        0,
        steps.into_iter().map(Instruction::new).collect::<Vec<_>>(),
    ));
}

fn label(actor: &mut Actor, name: &str, text: &str, anchor: UiAnchor, width: f64) {
    let set = |prop, value| K::SetUiProp {
        prop,
        element: Value::text(name),
        value,
    };
    script(
        actor,
        vec![
            K::WhenStarted,
            K::ShowLabel {
                element: Value::text(name),
                text: Value::text(text),
                anchor,
                x: Value::number(0.),
                y: Value::number(if anchor == UiAnchor::Top { 20. } else { -20. }),
                width: Value::number(width),
                height: Value::number(40.),
                parent: Value::text(""),
            },
            set(UiProp::Background, Value::text("#101725ec")),
            set(UiProp::Padding, Value::number(12.)),
        ],
    );
}

fn block(name: &str, color: &str, size: [f32; 3], at: [f32; 3]) -> Actor {
    let mut actor = Actor::new(
        name,
        Visual::Cuboid {
            color: color.into(),
            size,
        },
    );
    actor.components.placement_mut().position = at;
    actor
}

fn relay() -> Result<Project, String> {
    let mut p = sample::build("doorways", "Twisted relay (37°)", Mode::ThreeD)?;
    let library = p.physics.materials.clone();
    let scene = p.active_scene_mut();
    let twist = 37.0_f32;
    let centre = Vec3::new(3., -3., 0.);
    let turn = Quat::from_rotation_y(twist.to_radians());
    for actor in &mut scene.actors {
        if actor.name == "Camera" {
            for strand in actor.graph.strands_mut() {
                for ins in &mut strand.instructions {
                    if let K::ShowLabel { text, width, .. } = &mut ins.kind {
                        *text =
                            Value::text("1 Overview   2 Hall   3 Shaft   Amber 2 kg   Coral 1 kg");
                        *width = Value::number(600.);
                    }
                }
            }
        }
        if actor.name == "Hall" {
            let Some(ActorComponent::Room { room }) = actor.components.get_mut("Room") else {
                return Err("Missing hall: check the Doorways template".into());
            };
            room.doorway_3d.continuous = Some(ContinuousPortal {
                to_rotation: [0., twist, 0.],
                ..Default::default()
            });
        }
        // Turn the shaft's four frame pieces about its lip, leaving the rails straight.
        if (actor.name.starts_with("Gate") || actor.name.starts_with("Rim"))
            && actor.placement().position[0] > 0.
        {
            let pose = actor.components.placement_mut();
            pose.position = (centre + turn * (Vec3::from(pose.position) - centre)).into();
            pose.rotation[1] = twist;
        }
        if actor.name == "Crate" {
            actor.components.set_visual(Visual::Cuboid {
                color: "#FFB844".into(),
                size: [0.74; 3],
            });
            if let Some(ActorComponent::Rigidbody { rigidbody }) =
                actor.components.get_mut("Rigidbody")
            {
                rigidbody.mass = MassSource::Explicit { mass: 2. };
            }
        }
    }
    // Just inside the far lip, so the first impact occurs before either pivot crosses.
    let mut cargo = block("Cargo", "#FF746A", [0.74; 3], [3., -2.5, 0.]);
    cargo.components.placement_mut().rotation[1] = twist;
    let id = scene.add_actor(cargo);
    let mut spec = RigidbodySpec {
        interpolation: Interpolation::Interpolate,
        ..Default::default()
    };
    spec.constraints.freeze_rotation = [true; 3];
    scene.set_rigidbody(&id, spec, &library)?;
    scene.add_collider(&id, ColliderSpec::from_look(), &library)?;
    Ok(p)
}

fn rider(banner: bool) -> Result<Project, String> {
    let mut p = Project::starter(
        if banner { "Banner run" } else { "Deck launch" },
        Mode::ThreeD,
    );
    p.physics.stamp();
    let library = p.physics.materials.clone();
    let (scene, settings) = p.active_scene_and_settings();
    scene.actors.clear();
    scene.world.background = "#101725".into();
    scene.world.lighting.light_direction = [1., 3., 2.];
    scene.world.lighting.illuminance = 7350.;
    scene.world.lighting.ambient_brightness = 380.;
    let mut destination = String::new();
    for (exit, name, color) in [(true, "Landing", "#B9A0FF"), (false, "Launch", "#54E4C5")] {
        // Course coordinates use distance from the opening and lateral displacement.
        let point = |d, side, y| {
            if exit {
                [20. + d, y, side]
            } else {
                [side, y, d]
            }
        };
        let mut room = Actor::blank(name, Mode::ThreeD);
        room.components.remove("Look");
        room.components.placement_mut().position = point(7., 0., 1.75);
        room.components.insert(ActorComponent::Room {
            room: RoomSpec {
                size: [if exit { 14. } else { 8. }, 7.],
                depth: if exit { 8. } else { 14. },
                camera: false,
                doorway_3d: if exit {
                    RoomDoorway3::default()
                } else {
                    RoomDoorway3 {
                        to: destination,
                        face: RoomFace::Back,
                        to_face: RoomFace::Left,
                        size: [4., 4.5],
                        continuous: Some(ContinuousPortal::default()),
                        ..Default::default()
                    }
                },
                ..Default::default()
            },
        });
        destination = scene.add_actor(room);
        let mut piece = |name,
                         color,
                         [d, side, y]: [f32; 3],
                         [length, width, height]: [f32; 3],
                         solid|
         -> Result<(), String> {
            let size = if exit {
                [length, height, width]
            } else {
                [width, height, length]
            };
            let id = scene.add_actor(block(name, color, size, point(d, side, y)));
            if solid {
                scene.add_collider(&id, ColliderSpec::from_look(), &library)?;
            }
            Ok(())
        };
        piece("Runway", "#2A3A51", [7., 0., -0.35], [14., 4., 0.3], true)?;
        piece("End wall", "#415775", [13.8, 0., 1.6], [0.4, 4., 3.6], true)?;
        piece("Lintel", color, [0.1, 0., 4.1], [0.2, 4.4, 0.2], true)?;
        for side in [-1., 1.] {
            piece("Post", color, [0.1, side * 2.1, 1.9], [0.2, 0.2, 4.2], true)?;
            piece(
                "Barrier",
                "#415775",
                [7.1, side * 2.1, 0.5],
                [13.8, 0.2, 1.4],
                true,
            )?;
            piece(
                "Guide",
                color,
                [7.1, side * 2., 1.2],
                [13.8, 0.08, 0.08],
                false,
            )?;
            for d in 1..14 {
                piece(
                    "Metre",
                    color,
                    [d as f32, side * 1.7, -0.19],
                    [0.09, 0.43, 0.02],
                    false,
                )?;
            }
        }
        if exit {
            for d in [1., 2., 3.] {
                piece(
                    "Landing mark",
                    "#FFB844",
                    [d, 0., -0.19],
                    [0.1, 2.9, 0.02],
                    false,
                )?;
            }
            for i in -2i32..=2 {
                piece(
                    "Beacon",
                    "#FFB844",
                    [13.55, i as f32 * 0.42, 1.65],
                    [0.1, 0.25, 2.4 - i.abs() as f32 * 0.7],
                    false,
                )?;
            }
        }
    }
    let mut deck = block("Deck", "#FFB844", [3., 0.2, 2.8], [0., -0.1, 7.6]);
    for (key, z) in [("e", 1.6), ("q", 7.6)] {
        script(
            &mut deck,
            vec![
                K::WhenKeyPressed { key: key.into() },
                K::Glide {
                    seconds: Value::number(1.5),
                    x: Value::number(0.),
                    y: Value::number(-0.1),
                    z: Value::number(z),
                    easing: Default::default(),
                },
            ],
        );
    }
    let id = scene.add_actor(deck);
    scene.set_rigidbody(
        &id,
        RigidbodySpec {
            body_type: BodyType::Kinematic,
            ..Default::default()
        },
        &library,
    )?;
    scene.add_collider(&id, ColliderSpec::from_look(), &library)?;

    let mut player = Actor::blank("Rider", Mode::ThreeD);
    player.components.remove("Look");
    player.components.placement_mut().position = [0., 1.09, 7.6];
    let prompt = if banner {
        "E   Feed and launch     Q   Release and return"
    } else {
        "E   Ride and launch     Q   Reverse the deck"
    };
    label(&mut player, "Course", prompt, UiAnchor::Top, 472.);
    label(
        &mut player,
        "Movement",
        "WASD   Move     Space   Jump     Mouse   Look",
        UiAnchor::Bottom,
        500.,
    );
    for (room, text) in [
        ("Landing", "After landing, hold S for 0.5 s, then press Q"),
        ("Launch", prompt),
    ] {
        script(
            &mut player,
            vec![
                K::WhenEnterRoom { room: room.into() },
                K::SetUiProp {
                    prop: UiProp::Text,
                    element: Value::text("Course"),
                    value: Value::text(text),
                },
            ],
        );
    }
    // Only the deck glides. The motor jumps at 4 m/s and carries that speed past the brake.
    script(
        &mut player,
        vec![
            K::WhenKeyPressed { key: "e".into() },
            K::Wait {
                duration: Value::number(1.1),
            },
            K::MotorAct {
                action: MotorAction::Jump,
                x: Value::number(0.),
                y: Value::number(0.),
                z: Value::number(0.),
            },
        ],
    );
    let id = scene.add_actor(player);
    scene.apply_player_preset(
        &mut settings.input,
        &id,
        PlayerPreset::FirstPerson3d,
        false,
        &library,
    )?;
    if let Some(ActorComponent::CharacterMotor { motor }) = scene
        .actor_mut(&id)
        .and_then(|rider| rider.components.get_mut("CharacterMotor"))
    {
        motor.jump_cut = 1.;
    }
    if banner {
        banner::install(&mut p)?;
    }
    Ok(p)
}
