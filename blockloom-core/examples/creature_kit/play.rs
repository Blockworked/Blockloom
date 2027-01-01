//! Ordinary block strands and editable per-part lists. No script library needed.
use super::{marsh::*, rig::*};
use blockloom_core::{
    blocks::{Body, Instruction, InstructionKind as K, ListDef, ListItem, Strand, VariableDef},
    physics::{BodyType, ColliderSpec, Interpolation, RigidbodySpec},
    project::{Actor, Project},
    scene::{Axis, Mode, Visual},
    value::{Evaluated, Op, Value},
};

fn actor(p: &Part) -> Actor {
    let color = p.color.into();
    let mut a = Actor::new(
        &p.role,
        Visual::Cuboid {
            color,
            size: (2. * p.half).to_array(),
        },
    );
    a.components.placement_mut().position = p.at.to_array();
    a
}

pub(super) fn body(v: Vec<K>) -> Body {
    v.into_iter().map(Instruction::new).collect()
}
pub(super) fn strand(a: &mut Actor, v: Vec<K>) {
    a.graph.push_strand(Strand::with_instructions(
        460 * a.graph.strands.len() as i32,
        0,
        body(v),
    ));
}
pub(super) fn n(v: impl Into<f64>) -> Value {
    Value::number(v.into())
}
pub(super) fn op(o: Op, a: Value, b: Value) -> Value {
    Value::op(o, vec![a, b])
}
pub(super) fn sensor(name: &str, args: Vec<Value>) -> Value {
    Value::op(Op::from_name(name), args)
}
fn key(k: &str) -> Value {
    sensor("KeyDown", vec![Value::text(k)])
}
fn frame() -> Value {
    Value::Var {
        name: "Frame".into(),
    }
}
fn step(v: f64) -> K {
    K::ChangeVariable {
        name: "Frame".into(),
        value: n(v),
    }
}
fn test() -> K {
    K::WhenTestRuns {
        name: "Marsh crossing".into(),
    }
}
pub(super) fn near(actual: Value, expected: Value, why: &str) -> K {
    K::Verb {
        verb: "expect".into(),
        args: vec![
            op(
                Op::Lt,
                op(Op::Math, Value::text("Abs"), op(Op::Sub, actual, expected)),
                n(0.0002),
            ),
            Value::text(why),
        ],
    }
}

// Author a pair of ordinary angle tracks looking along the segment's local X.
fn aim(a: &mut Actor, walk: &Walk, i: usize, end: usize, checks: &mut Vec<K>) -> Vec<K> {
    let mut result = vec![];
    let turns = walk
        .iter()
        .map(|pose| {
            let d = (pose[end].at - pose[i].at).normalize();
            [
                (-d.z).atan2(d.x).to_degrees(),
                d.y.clamp(-1., 1.).asin().to_degrees(),
            ]
        })
        .collect::<Vec<_>>();
    // The sensor reports XYZ Euler angles. Past 90 degrees yaw it flips both other axes.
    let angle = |key: &str| sensor("MyRotation", vec![Value::text(key)]);
    let trig = |f: &str, v| op(Op::Math, Value::text(f), v);
    checks.push(near(
        trig("Sin", angle("X")),
        n(0.),
        &format!("{} left its joint plane", a.name),
    ));
    for (axis, label, key, j) in [(Axis::Y, "Yaw", "Y", 0), (Axis::Z, "Roll", "Z", 1)] {
        let initial = turns[0][j];
        a.components.placement_mut().rotation[axis.index()] = initial;
        a.graph.lists.push(ListDef {
            name: label.into(),
            items: turns
                .iter()
                .map(|v| ListItem::Number(v[j].into()))
                .collect(),
            editor_visible: false,
            editor_x: 0,
            editor_y: 0,
        });
        let expected = sensor("ListItem", vec![frame(), Value::text(label)]);
        for f in ["Sin", "Cos"] {
            let x = trig(f, angle(key));
            let measured = if j == 0 && f == "Sin" {
                x
            } else {
                op(Op::Mul, x, trig("Cos", angle("X")))
            };
            checks.push(near(
                measured,
                trig(f, expected.clone()),
                &format!("{} {label} {f} left its joint track", a.name),
            ));
        }
        result.push(K::SetRotation {
            axis,
            degrees: expected,
        });
    }
    result
}

fn animate(a: &mut Actor, walk: &Walk, i: usize, gate: Option<(&str, usize)>, end: Option<usize>) {
    a.graph.variables.push(VariableDef {
        name: "Frame".into(),
        value: Evaluated::Number(1.),
    });
    let mut checks = vec![];
    let [x, y, z] = [0, 1, 2].map(|axis| {
        let name = ["X", "Y", "Z"][axis];
        let initial = walk[0][i].at[axis];
        let v = if walk.iter().all(|p| p[i].at[axis] == initial) {
            n(initial)
        } else {
            a.graph.lists.push(ListDef {
                name: name.into(),
                items: walk
                    .iter()
                    .map(|p| ListItem::Number(p[i].at[axis].into()))
                    .collect(),
                editor_visible: false,
                editor_x: 0,
                editor_y: 0,
            });
            sensor("ListItem", vec![frame(), Value::text(name)])
        };
        checks.push(near(
            sensor("MyPosition", vec![Value::text(name)]),
            v.clone(),
            &format!("{} {name} left its track", a.name),
        ));
        v
    });
    let facing = end
        .map(|j| aim(a, walk, i, j, &mut checks))
        .unwrap_or_default();
    // Compare the previous applied pose before issuing this tick's motion.
    let mut can_step = op(Op::Lt, frame(), n(walk.len() as f64));
    if let Some((name, last)) = gate {
        let height = sensor("ActorPosition", vec![Value::text(name), Value::text("Y")]);
        can_step = op(
            Op::And,
            can_step,
            op(
                Op::Or,
                op(Op::Lt, frame(), n(last as f64)),
                op(Op::Lt, height, n(-0.6)),
            ),
        );
    }
    let travel = K::IfElse {
        condition: key("left arrow"),
        then_body: body(vec![K::If {
            condition: op(Op::Gt, frame(), n(1.)),
            body: body(vec![step(-1.)]),
        }]),
        else_body: body(vec![K::If {
            condition: can_step,
            body: body(vec![step(1.)]),
        }]),
    };
    a.graph.variables.push(VariableDef {
        name: "Verify".into(),
        value: Evaluated::Number(0.),
    });
    strand(
        a,
        vec![
            test(),
            K::SetVariable {
                name: "Verify".into(),
                value: n(1.),
            },
        ],
    );
    strand(
        a,
        vec![
            K::WhenStarted,
            K::Forever {
                body: body(
                    vec![
                        K::If {
                            condition: Value::Var {
                                name: "Verify".into(),
                            },
                            body: body(checks),
                        },
                        K::If {
                            condition: Value::op(Op::Not, vec![key("space")]),
                            body: body(vec![travel]),
                        },
                        K::GoTo { x, y, z },
                    ]
                    .into_iter()
                    .chain(facing)
                    .collect(),
                ),
            },
        ],
    );
}

pub(super) fn install(project: &mut Project, a: Actor, moving: bool) -> Result<(), String> {
    let library = project.physics.materials.clone();
    let scene = project.active_scene_mut();
    let id = scene.add_actor(a);
    if moving {
        scene.set_rigidbody(
            &id,
            RigidbodySpec {
                body_type: BodyType::Kinematic,
                interpolation: Interpolation::Interpolate,
                ..Default::default()
            },
            &library,
        )?;
    }
    scene.add_collider(&id, ColliderSpec::from_look(), &library)?;
    Ok(())
}

pub fn project(walks: &[(Plan, Walk)], stage: &Pose, blocked: bool) -> Result<Project, String> {
    directed(walks, stage, blocked, &Default::default())
}

pub fn directed(
    walks: &[(Plan, Walk)],
    stage: &Pose,
    blocked: bool,
    joints: &std::collections::BTreeMap<String, String>,
) -> Result<Project, String> {
    let mut project = Project::starter("Tide pools", Mode::ThreeD);
    project.physics.stamp();
    let scene = project.active_scene_mut();
    scene.actors.clear();
    let world = &mut scene.world;
    world.fixed_rate = 60.;
    world.camera.position = [0.8, 2.65, 5.15];
    world.camera.look_at = [0., 0.52, 0.];
    world.background = "#193447".into();
    world.lighting.light_direction = [2., 4., 3.];
    world.lighting.illuminance = 5500.;
    world.lighting.ambient_brightness = 480.;
    world.post.exposure_ev = 9.4;
    for p in stage {
        install(&mut project, actor(p), false)?;
    }
    let mut judge = Actor::blank("Crossing check", Mode::ThreeD);
    judge.components.remove("Look");
    let mut verdict = vec![test(), K::Wait { duration: n(8.5) }];
    for (plan, walk) in walks {
        let dam = format!("{} dam", plan.name());
        let gate = if blocked {
            let p = barrier(*plan);
            let mut a = actor(&p);
            a.name = dam.clone();
            strand(
                &mut a,
                vec![
                    K::WhenKeyPressed { key: "g".into() },
                    K::GoTo {
                        x: n(p.at.x),
                        y: n(-0.8),
                        z: n(p.at.z),
                    },
                ],
            );
            install(&mut project, a, true)?;
            let hit =
                obstruction(walk, &vec![p]).ok_or("Missed dam: check the obstacle position")?;
            Some((dam.as_str(), hit.tick))
        } else {
            None
        };
        let end = gate.map_or(walk.len(), |(_, last)| last) - 1;
        for (i, p) in walk[0].iter().enumerate() {
            let mut a = actor(p);
            a.name = format!("{} {}", plan.name(), p.role);
            let to = joints
                .get(&p.role)
                .map(|key| {
                    walk[0].iter().position(|p| &p.role == key).ok_or_else(|| {
                        format!("Missing socket {key}: bind the other end of {}", p.role)
                    })
                })
                .transpose()?;
            animate(&mut a, walk, i, gate, to);
            verdict.push(near(
                sensor(
                    "ActorPosition",
                    vec![Value::text(&a.name), Value::text("X")],
                ),
                n(walk[end][i].at.x),
                &format!("{} missed destination", a.name),
            ));
            install(&mut project, a, true)?;
        }
    }
    verdict.push(K::Verb {
        verb: "pass_test".into(),
        args: vec![],
    });
    strand(&mut judge, verdict);
    project.active_scene_mut().add_actor(judge);
    if let Some(issue) = project
        .active_scene()
        .physics_plan(&project.physics)
        .errors()
        .next()
    {
        return Err(issue.message.clone());
    }
    Ok(project)
}

pub fn bindings(project: &Project) -> Result<Vec<blockloom_core::creature_kit::Rig>, String> {
    use blockloom_core::creature_kit::{Function::*, Profile, Rig};
    let mut rigs = vec![];
    for plan in [Plan::Crawler, Plan::Wader] {
        let mut rig = Rig {
            family: plan.name().into(),
            profile: Profile::Blocks,
            motion: "gait.v1".into(),
            behavior: "crossing.v1".into(),
            roles: Default::default(),
        };
        for a in &project.active_scene().actors {
            let Some(role) = a.name.strip_prefix(&format!("{} ", plan.name())) else {
                continue;
            };
            let class = if role.starts_with("Mark") {
                Mark
            } else if role.ends_with("Toe") {
                Support
            } else if role.contains("Shin") || role.contains("Upper") {
                Limb
            } else if role.starts_with("Eye") {
                Eye
            } else {
                Body
            };
            let socket = match class {
                Mark if plan == Plan::Crawler => Some("Crown"),
                Mark if role.contains("Near") => Some("Wing 1"),
                Mark => Some("Wing 0"),
                _ if role == "Hull" => None,
                _ => Some("Hull"),
            };
            rig.bind(role, class, socket, a.id.clone())?;
        }
        if rig.roles.is_empty() {
            continue;
        }
        rig.verify(project, &[("Hull", Body)])?;
        rigs.push(rig);
    }
    Ok(rigs)
}
