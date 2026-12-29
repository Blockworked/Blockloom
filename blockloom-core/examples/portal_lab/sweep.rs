//! An eight-second shuttle. Only the catcher gives the orb a scripted impulse.
use super::*;
use blockloom_core::{
    blocks::{Body, VariableDef},
    components::{CameraAttach, CameraView},
    physics::ContactPhase,
    project::Scene,
    scene::Axis,
    tilemap::PortalMotion,
    value::{Evaluated, Op},
};
use glam::EulerRot;

const GATE: f32 = -3.2;
const EXIT: f32 = 1.6;
const TEAL: &str = "#49EBC4";
const LILAC: &str = "#BEA0FF";
const AMBER: &str = "#FFBC47";
const AUTO: &str = "Auto return    Gate launches a resting orb at 2 m/s";
const HOLD: &str = "Hold at catcher    R enables the next return pulse";
const PULSE: f64 = 142.;

fn body(steps: Vec<K>) -> Body {
    steps.into_iter().map(Instruction::new).collect()
}

fn n(x: f64) -> Value {
    Value::number(x)
}

fn var(name: &str) -> Value {
    Value::Var { name: name.into() }
}

fn op(operator: Op, a: Value, b: Value) -> Value {
    Value::op(operator, vec![a, b])
}

fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}

fn local(actor: &mut Actor, name: &str, value: f64) {
    actor.graph.variables.push(VariableDef {
        name: name.into(),
        value: Evaluated::Number(value),
    });
}

// A Forever strand runs once per fixed step. Count integers so long sessions stay in phase.
fn cycle(actor: &mut Actor, mut steps: Vec<K>) {
    local(actor, "Beat", 0.);
    steps.insert(
        0,
        set(
            "Beat",
            op(Op::Mod, op(Op::Add, var("Beat"), n(1.)), n(480.)),
        ),
    );
    script(
        actor,
        vec![K::WhenStarted, K::Forever { body: body(steps) }],
    );
}

// Only the four decorative frame pieces follow this block strand. The Room owns the aperture.
fn marker() -> Actor {
    let mut gate = Actor::blank("Moving gate", Mode::ThreeD);
    gate.components.remove("Look");
    gate.components.placement_mut().position = [GATE, 0., 0.];
    local(&mut gate, "Stroke", 0.);
    // Fold each four-second leg onto [-2, 2], then round its turning point.
    let seconds = op(Op::Div, var("Beat"), n(60.));
    let shifted = op(Op::Mod, op(Op::Add, seconds, n(2.)), n(8.));
    let triangle = op(
        Op::Sub,
        n(2.),
        op(Op::Math, Value::text("Abs"), op(Op::Sub, shifted, n(4.))),
    );
    let brake = |sign: f64| {
        let distance = op(Op::Mul, n(sign), var("Stroke"));
        let end = op(Op::Sub, n(2.), distance.clone());
        let half_square = op(Op::Mul, n(0.5), op(Op::Mul, end.clone(), end));
        K::If {
            condition: op(Op::Gt, distance, n(1.)),
            body: body(vec![set(
                "Stroke",
                op(Op::Mul, n(sign), op(Op::Sub, n(1.5), half_square)),
            )]),
        }
    };
    cycle(
        &mut gate,
        vec![
            set("Stroke", triangle),
            brake(1.),
            brake(-1.),
            K::GoTo {
                x: op(
                    Op::Sub,
                    n(f64::from(GATE)),
                    op(Op::Mul, n(2.), var("Stroke")),
                ),
                y: n(0.),
                z: n(0.),
            },
        ],
    );
    gate
}

fn orb() -> Actor {
    let mut orb = Actor::new(
        "Orb",
        Visual::Sphere {
            color: AMBER.into(),
            radius: 0.4,
        },
    );
    orb.components.placement_mut().position = [-4.47, 0., 0.];
    local(&mut orb, "Auto return", 1.);
    local(&mut orb, "Caught", 0.);
    label(&mut orb, "Return", AUTO, UiAnchor::Top, 540.);
    label(
        &mut orb,
        "Controls",
        "H Hold    R Resume      1 Overview    2 Gate    3 Catcher",
        UiAnchor::Bottom,
        590.,
    );
    let message = |value| K::SetUiProp {
        prop: UiProp::Text,
        element: Value::text("Return"),
        value,
    };
    for (key, enabled, text) in [("h", 0., HOLD), ("r", 1., AUTO)] {
        script(
            &mut orb,
            vec![
                K::WhenKeyPressed { key: key.into() },
                set("Auto return", n(enabled)),
                message(Value::text(text)),
            ],
        );
    }
    script(
        &mut orb,
        vec![
            K::WhenCollision {
                with: "Catcher".into(),
                phase: ContactPhase::Enter,
                scope: Default::default(),
            },
            set("Caught", n(1.)),
        ],
    );
    // Fire only after a real hit. The returning orb reaches the mouth on its straight leg.
    let ready = op(Op::And, var("Caught"), var("Auto return"));
    let left = op(Op::Mod, op(Op::Sub, n(PULSE), var("Beat")), n(480.));
    let countdown = op(
        Op::Join,
        Value::text("Caught    Return pulse in "),
        op(
            Op::Join,
            op(Op::Div, left.clone(), n(60.)),
            Value::text(" s"),
        ),
    );
    cycle(
        &mut orb,
        vec![
            K::If {
                condition: op(
                    Op::And,
                    ready.clone(),
                    op(Op::Eq, op(Op::Mod, left, n(60.)), n(0.)),
                ),
                body: body(vec![message(countdown)]),
            },
            K::If {
                condition: op(Op::And, ready, op(Op::Eq, var("Beat"), n(PULSE))),
                body: body(vec![
                    K::ApplyImpulse {
                        x: n(-2.),
                        y: n(0.),
                        z: n(0.),
                    },
                    set("Caught", n(0.)),
                    message(Value::text(AUTO)),
                ]),
            },
        ],
    );
    orb
}

fn camera(scene: &mut Scene) {
    let overview = [0., 2.9, 9.3];
    scene.world.camera.position = overview;
    scene.world.camera.look_at = [0.; 3];
    let mut eye = Actor::blank("Camera", Mode::ThreeD);
    eye.components.remove("Look");
    eye.components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            view: CameraView::FirstPerson,
            offset: [0.; 3],
            pitch: 0.,
            fov: 65.,
            ..Default::default()
        },
    });
    for (key, at, target) in [
        ("1", overview, [0.; 3]),
        ("2", [-6.85, 0.52, 0.48], [GATE, 0., 0.]),
        ("3", [5.65, 0.85, 2.55], [3.3, 0., 0.]),
    ] {
        let turn = Quat::look_at_rh(at.into(), target.into(), Vec3::Y).inverse();
        if key == "1" {
            let (x, y, z) = turn.to_euler(EulerRot::XYZ);
            let pose = eye.components.placement_mut();
            pose.position = at;
            pose.rotation = [x, y, z].map(f32::to_degrees);
        }
        let [x, y, z] = at.map(|v| n(f64::from(v)));
        let mut steps = vec![K::WhenKeyPressed { key: key.into() }, K::GoTo { x, y, z }];
        let (yaw, pitch, roll) = turn.to_euler(EulerRot::YXZ);
        for (axis, v) in [(Axis::X, pitch), (Axis::Y, yaw), (Axis::Z, roll)] {
            steps.push(K::SetRotation {
                axis,
                degrees: n(f64::from(v.to_degrees())),
            });
        }
        script(&mut eye, steps);
    }
    scene.add_actor(eye);
}

fn track(scene: &mut Scene, x: f32, length: f32, color: &str, back: &str) {
    scene.add_actor(block("Bed", back, [length, 2.32, 0.18], [x, 0., -1.03]));
    scene.add_actor(block(
        "Channel",
        "#102038",
        [length, 1.56, 0.08],
        [x, 0., -0.91],
    ));
    for sign in [-1., 1.] {
        scene.add_actor(block(
            "Rail",
            "#556D86",
            [length, 0.12, 1.36],
            [x, sign * 1.05, -0.25],
        ));
        scene.add_actor(block(
            "Runner",
            color,
            [length, 0.04, 0.04],
            [x, sign * 1.05, 0.44],
        ));
        for mark in 1..(2. * length) as i32 {
            let d = x - length * 0.5 + 0.5 * mark as f32;
            let h = if mark % 2 == 0 { 0.2 } else { 0.09 };
            scene.add_actor(block(
                "Scale",
                "#91B1CA",
                [0.042, h, 0.04],
                [d, sign * (0.76 - 0.5 * h), -0.85],
            ));
        }
    }
}

fn frame(scene: &mut Scene, x: f32, color: &str, parent: Option<&str>) {
    for sign in [-1., 1.] {
        for (size, at) in [
            ([0.22, 0.19, 1.96], [x, sign * 0.91, 0.]),
            ([0.085, 1.72, 0.09], [x, 0., sign * 0.94]),
        ] {
            let mut rim = block("Rim", color, size, at);
            if let Some(parent) = parent {
                rim.components.set_parent(parent);
            }
            scene.add_actor(rim);
        }
    }
}

pub(super) fn project() -> Result<Project, String> {
    let mut project = Project::starter("Shuttle catch", Mode::ThreeD);
    project.physics.stamp();
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    scene.actors.clear();
    scene.world.gravity = [0.; 3];
    scene.world.fixed_rate = 60.;
    scene.world.background = "#101725".into();
    scene.world.lighting.light_direction = [1., 3., 8.];
    scene.world.lighting.illuminance = 7350.;
    scene.world.lighting.ambient_brightness = 380.;
    camera(scene);
    let mut to = String::new();
    for (name, x, exit) in [("Receiver", EXIT + 3., true), ("Sender", GATE - 3., false)] {
        let mut room = Actor::blank(name, Mode::ThreeD);
        room.components.remove("Look");
        room.components.placement_mut().position = [x, 0., 0.];
        room.components.insert(ActorComponent::Room {
            room: RoomSpec {
                size: [6., 3.],
                depth: 4.,
                camera: false,
                doorway_3d: if exit {
                    RoomDoorway3::default()
                } else {
                    RoomDoorway3 {
                        face: RoomFace::Right,
                        to_face: RoomFace::Left,
                        to,
                        size: [1.8, 1.64],
                        continuous: Some(ContinuousPortal {
                            motion: Some(PortalMotion {
                                period: 8.,
                                velocity: [-2., 0., 0.],
                                ..Default::default()
                            }),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }
                },
                ..Default::default()
            },
        });
        to = scene.add_actor(room);
    }
    let gate = scene.add_actor(marker());
    track(scene, -3.6, 7.4, TEAL, "#17505A");
    track(scene, 4.3, 5.4, LILAC, "#403365");
    frame(scene, GATE, TEAL, Some(&gate));
    frame(scene, EXIT, LILAC, None);
    for i in 0..5 {
        let x = 5.42 + i as f32 * 0.3;
        let h = 1.44 - i as f32 * 0.2;
        scene.add_actor(block("Coil", LILAC, [0.13, h, 0.92], [x, 0., 0.]));
    }
    let stop = scene.add_actor(block(
        "Catcher",
        "#F98573",
        [0.2, 1.54, 1.44],
        [5.1, 0., 0.],
    ));
    scene.add_collider(&stop, ColliderSpec::from_look(), &library)?;
    let orb = scene.add_actor(orb());
    scene.set_rigidbody(
        &orb,
        RigidbodySpec {
            mass: MassSource::Explicit { mass: 2. },
            interpolation: Interpolation::Interpolate,
            ..Default::default()
        },
        &library,
    )?;
    scene.add_collider(&orb, ColliderSpec::from_look(), &library)?;
    Ok(project)
}
