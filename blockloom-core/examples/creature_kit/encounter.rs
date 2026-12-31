//! One authority moves the load: the ordinary actor hierarchy.
mod response;
use super::{
    keywing::*,
    play::{body, install, n, near, op, sensor, strand},
};
use blockloom_core::{
    blocks::{InstructionKind as K, ListDef, ListItem, VariableDef},
    creature_kit::{
        Profile::{self, *},
        Rig,
    },
    project::{Actor, Project},
    scene::{Axis, Mode, Visual},
    value::{Evaluated, Op, Value},
};
use glam::Vec3;

fn shape(profile: Profile, p: &Piece) -> Result<Visual, String> {
    let color = p.color.into();
    let size = p.size;
    Ok(match profile {
        Planar if p.round => Visual::Circle {
            color,
            radius: size.x * 6.25,
        },
        Planar => Visual::Rect {
            color,
            size: [size.x * 12.5, size.y * 12.5],
        },
        Smooth if p.round => Visual::Sphere {
            color,
            radius: size.x / 16.,
        },
        Smooth if p.key == "handle" || p.key == "badge" => Visual::Cuboid {
            color,
            size: (size / 8.).to_array(),
        },
        Cubic => {
            let cells = size.as_uvec3();
            if cells.as_vec3() != size || cells.min_element() == 0 || cells.max_element() > 16 {
                return Err(format!(
                    "{} has fractional cells: use 1 to 16 whole eighths",
                    p.key
                ));
            }
            Visual::Cuboid {
                color,
                size: (cells.as_vec3() / 8.).to_array(),
            }
        }
        _ => return Err(format!("Unsupported part {}: choose a round body", p.key)),
    })
}

fn at(profile: Profile, v: Vec3) -> Vec3 {
    if profile == Planar {
        Vec3::new((v.x + 9.) * 12.5, v.y * 12.5, v.z)
    } else {
        v / 8.
    }
}
fn var(name: &str) -> Value {
    Value::Var { name: name.into() }
}
fn eq(a: Value, b: Value) -> Value {
    op(Op::Eq, a, b)
}
fn when(condition: Value, steps: Vec<K>) -> K {
    K::If {
        condition,
        body: body(steps),
    }
}
fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}
fn local(a: &mut Actor, name: &str) {
    a.graph.variables.push(VariableDef {
        name: name.into(),
        value: Evaluated::Number(0.),
    })
}
fn tick() -> Value {
    var("Tick")
}
fn on(t: usize) -> Value {
    eq(tick(), n(t as f64))
}
fn test() -> K {
    K::WhenTestRuns {
        name: "Key delivery".into(),
    }
}
fn expect(condition: Value, why: &str) -> K {
    K::Verb {
        verb: "expect".into(),
        args: vec![condition, Value::text(why)],
    }
}
fn parent() -> Value {
    sensor("MyParent", vec![])
}
fn pos(id: &str, axis: &str) -> Value {
    sensor("ActorPosition", vec![Value::text(id), Value::text(axis)])
}

// The load itself checks the current grip and owns both parent changes.
fn pickup(profile: Profile, rig: &Rig, clip: &Clip, channel: Option<&response::Channel>) -> Vec<K> {
    let jaw = &rig.roles["jaw"].actor;
    let mut eligible = op(Op::And, var("In range"), eq(parent(), Value::text("")));
    for part in &clip[GRAB] {
        if !matches!(
            part.key.as_str(),
            "handle" | "key" | "upper.tip" | "lower.tip" | "jaw"
        ) {
            continue;
        }
        let expected = at(profile, part.at);
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            if i == 2 && profile == Planar {
                continue;
            }
            let delta = op(
                Op::Sub,
                pos(&rig.roles[&part.key].actor, axis),
                n(expected[i]),
            );
            let close = op(Op::Lt, op(Op::Math, Value::text("Abs"), delta), n(0.0002));
            eligible = op(Op::And, eligible, close);
        }
    }
    if let Some(channel) = channel {
        eligible = channel.guard(op(Op::And, eligible, var("Pads touching")));
    }
    let owns = eq(parent(), Value::text(jaw));
    vec![
        when(
            on(GRAB),
            vec![when(
                eligible,
                vec![K::SetParent {
                    parent: Value::text(jaw),
                }],
            )],
        ),
        when(
            on(RELEASE),
            vec![when(
                owns.clone(),
                vec![K::SetParent {
                    parent: Value::text(""),
                }],
            )],
        ),
        when(
            var("Verify"),
            vec![
                when(
                    on(GRAB),
                    vec![expect(eq(parent(), Value::text("")), "Key already held")],
                ),
                when(
                    op(
                        Op::And,
                        op(Op::Gt, tick(), n((GRAB + 1) as f64)),
                        op(Op::Lt, tick(), n(RELEASE as f64)),
                    ),
                    vec![expect(owns, "Jaw lost the key")],
                ),
                when(
                    on(RELEASE + 2),
                    vec![expect(eq(parent(), Value::text("")), "Key never released")],
                ),
            ],
        ),
    ]
}

pub type Angles = std::collections::BTreeMap<String, (Axis, Vec<f32>)>;

fn track(
    a: &mut Actor,
    profile: Profile,
    rig: &Rig,
    clip: &Clip,
    i: usize,
    angles: &Angles,
    channel: Option<&response::Channel>,
) {
    let name = &clip[0][i].key;
    local(a, "Tick");
    local(a, "Verify");
    strand(a, vec![test(), set("Verify", n(1.))]);
    let mut checks = vec![];
    let [x, y, z] = [0, 1, 2].map(|axis| {
        let key = ["X", "Y", "Z"][axis];
        let values = clip
            .iter()
            .map(|p| at(profile, p[i].at)[axis])
            .collect::<Vec<_>>();
        let v = if values.iter().all(|v| *v == values[0]) {
            n(values[0])
        } else {
            a.graph.lists.push(ListDef {
                name: key.into(),
                items: values.iter().map(|&v| ListItem::Number(v.into())).collect(),
                editor_visible: false,
                editor_x: 0,
                editor_y: 0,
            });
            sensor(
                "ListItem",
                vec![op(Op::Add, tick(), n(1.)), Value::text(key)],
            )
        };
        if axis != 2 || profile != Planar {
            checks.push(near(
                sensor("MyPosition", vec![Value::text(key)]),
                v.clone(),
                &format!("{name} {key} left the expected path"),
            ));
        }
        v
    });
    let mut actions = vec![when(var("Verify"), checks)];
    if name == "eye" {
        let distance = sensor("DistanceTo", vec![Value::text(&rig.roles["handle"].actor)]);
        let radius = if profile == Planar { 200. } else { 2. };
        let sense = op(
            Op::And,
            op(Op::Lt, distance, n(radius)),
            Value::op(Op::Not, vec![sensor("KeyDown", vec![Value::text("space")])]),
        );
        actions.push(when(
            on(GRAB - 6),
            vec![when(
                sense,
                vec![K::Broadcast {
                    name: "Handle in reach".into(),
                }],
            )],
        ));
    }
    let pads = !angles.is_empty();
    if name == "handle" && pads {
        let touches = |role: &str| sensor("Touching", vec![Value::text(&rig.roles[role].actor)]);
        let held = op(Op::And, touches("upper.tip"), touches("lower.tip"));
        actions.push(when(
            on(GRAB - 2),
            vec![when(
                held.clone(),
                vec![K::Broadcast {
                    name: "Both pads touching".into(),
                }],
            )],
        ));
        let carrying = op(
            Op::And,
            op(Op::Gt, tick(), n((GRAB - 4) as f64)),
            op(Op::Lt, tick(), n(RELEASE as f64)),
        );
        actions.push(when(
            op(Op::And, carrying.clone(), Value::op(Op::Not, vec![held])),
            vec![K::Broadcast {
                name: response::SLIPPED.into(),
            }],
        ));
        actions.push(when(
            op(Op::And, var("Verify"), carrying),
            vec![
                expect(touches("upper.tip"), "Upper pad lost contact"),
                expect(touches("lower.tip"), "Lower pad lost contact"),
            ],
        ));
    }
    if name == "key" {
        local(a, "In range");
        if pads {
            local(a, "Pads touching");
            strand(
                a,
                vec![
                    K::WhenMessage {
                        name: "Both pads touching".into(),
                    },
                    set("Pads touching", n(1.)),
                ],
            );
        }
        strand(
            a,
            vec![
                K::WhenMessage {
                    name: "Handle in reach".into(),
                },
                set("In range", n(1.)),
            ],
        );
        actions.extend(pickup(profile, rig, clip, channel))
    }
    if name == "crest" {
        if angles.contains_key(name) {
            local(a, "Call pose");
        }
        for (time, color) in [(CALL, FLASH), (QUIET, REST)] {
            actions.push(when(
                on(time - 1),
                vec![
                    if angles.contains_key(name) {
                        K::SetVariable {
                            name: "Call pose".into(),
                            value: n(if time == CALL { 1. } else { 0. }),
                        }
                    } else {
                        K::SetColor {
                            color: Value::text(color),
                        }
                    },
                    K::Broadcast {
                        name: if time == CALL {
                            "Keywing call"
                        } else {
                            "Call ends"
                        }
                        .into(),
                    },
                ],
            ));
        }
    }
    // Parenting runs after the physics step. Clamp the pads in the same frame as the load.
    let pad = pads && matches!(name.as_str(), "upper.tip" | "lower.tip");
    if pad {
        for (time, id) in [(GRAB, rig.roles["jaw"].actor.as_str()), (RELEASE, "")] {
            actions.push(when(
                on(time),
                vec![K::SetParent {
                    parent: Value::text(id),
                }],
            ));
        }
    }
    actions.push(K::ChangeVariable {
        name: "Tick".into(),
        value: n(1.),
    });
    if pad {
        let open = op(
            Op::Or,
            op(Op::Lt, tick(), n((GRAB + 1) as f64)),
            op(Op::Gt, tick(), n(RELEASE as f64)),
        );
        actions.push(when(open, vec![K::GoTo { x, y, z }]));
    } else if name != "key" && name != "handle" {
        actions.push(K::GoTo { x, y, z });
    }
    if let Some((axis, values)) = angles.get(name) {
        let key = match axis {
            Axis::X => "Pitch",
            Axis::Y => "Yaw",
            Axis::Z => "Roll",
        };
        a.graph.lists.push(ListDef {
            name: key.into(),
            items: values.iter().map(|&v| ListItem::Number(v.into())).collect(),
            editor_visible: false,
            editor_x: 0,
            editor_y: 0,
        });
        actions.push(K::SetRotation {
            axis: *axis,
            degrees: sensor(
                "ListItem",
                vec![op(Op::Add, tick(), n(1.)), Value::text(key)],
            ),
        });
    }
    strand(
        a,
        vec![
            K::WhenStarted,
            K::Repeat {
                count: n(END as f64),
                body: body(actions),
            },
        ],
    );
}

pub fn bake(b: &Bird, clip: &Clip, port: &Port, far: bool) -> Result<(Project, Rig), String> {
    articulated(b, clip, port, far, &Angles::new())
}
pub fn articulated(
    b: &Bird,
    clip: &Clip,
    port: &Port,
    far: bool,
    angles: &Angles,
) -> Result<(Project, Rig), String> {
    if angles
        .values()
        .any(|(_, v)| v.len() != clip.len() || v.iter().any(|x| !x.is_finite()))
    {
        return Err("Incomplete articulation: restore one angle per tick".into());
    }
    clearance(clip, port, b.profile)?;
    let profile = b.profile;
    let mode = if profile == Planar {
        Mode::TwoD
    } else {
        Mode::ThreeD
    };
    let mut game = Project::starter("Scarlet keywing", mode);
    game.physics.stamp();
    let scene = game.active_scene_mut();
    scene.actors.clear();
    scene.world.fixed_rate = 60.;
    scene.world.background = "#173048".into();
    scene.world.camera.position = if mode == Mode::TwoD {
        [0.; 3]
    } else {
        [-1.125, 0.4, if far { 6.4 } else { 4.4 }]
    };
    scene.world.camera.look_at = [-1.125, 0., 0.];
    scene.world.camera.zoom = if far { 0.8 } else { 1.45 };
    scene.world.lighting.illuminance = 5000.;
    scene.world.lighting.ambient_brightness = 480.;
    scene.world.post.exposure_ev = 9.3;
    let mut rig = Rig {
        family: FAMILY.into(),
        profile,
        motion: "hover-and-withdraw.v1".into(),
        behavior: "sense-clasp-call-release.v1".into(),
        roles: Default::default(),
    };
    let mut pieces = vec![];
    for p in &clip[0] {
        let mut a = Actor::new(&p.key, shape(profile, p)?);
        a.components.placement_mut().position = at(profile, p.at).to_array();
        rig.bind(&p.key, p.kind, p.socket, a.id.clone())?;
        if profile == Cubic {
            rig.roles.get_mut(&p.key).unwrap().cells =
                Some(blockloom_core::creature_kit::CellBlock {
                    dimensions: p.size.to_array().map(|v| v as u8),
                    material: p.color.into(),
                });
        }
        pieces.push(a);
    }
    let mut walls = vec![];
    for (i, (centre, size)) in port.blocks().into_iter().enumerate() {
        let color = "#528890".into();
        let mut a = Actor::new(
            format!("Port {i}"),
            if profile == Planar {
                Visual::Rect {
                    color,
                    size: [size.x * 12.5, size.y * 12.5],
                }
            } else {
                Visual::Cuboid {
                    color,
                    size: (size / 8.).to_array(),
                }
            },
        );
        a.components.placement_mut().position = at(profile, centre).to_array();
        walls.push(a);
    }
    let channel = (!angles.is_empty()).then(|| response::Channel::new(b, &rig, clip, &walls[0]));
    for (i, mut a) in pieces.into_iter().enumerate() {
        if a.name == "handle" {
            a.components.set_parent(&rig.roles["key"].actor);
        }
        if let Some((axis, values)) = angles.get(&a.name) {
            a.components.placement_mut().rotation[axis.index()] = values[0];
        }
        track(&mut a, profile, &rig, clip, i, angles, channel.as_ref());
        install(&mut game, a, true)?;
    }
    let lower = walls[0].id.clone();
    for (i, wall) in walls.into_iter().enumerate() {
        install(&mut game, wall, i == 0 && channel.is_some())?;
    }
    if let Some(channel) = channel {
        channel.install(&mut game, &rig, &lower);
    }
    let mut witness = Actor::blank("Receiver", mode);
    witness.components.remove("Look");
    local(&mut witness, "Heard");
    for (message, v) in [("Keywing call", 1.), ("Call ends", 2.)] {
        strand(
            &mut witness,
            vec![
                K::WhenMessage {
                    name: message.into(),
                },
                set("Heard", n(v)),
            ],
        );
    }
    let key = &rig.roles["key"].actor;
    let end = at(
        profile,
        clip[END].iter().find(|p| p.key == "key").unwrap().at,
    );
    strand(
        &mut witness,
        vec![
            test(),
            K::Wait { duration: n(2.45) },
            expect(eq(var("Heard"), n(1.)), "Missed the call"),
            K::Wait { duration: n(3.) },
            expect(eq(var("Heard"), n(2.)), "Call stayed on"),
            near(pos(key, "X"), n(end.x), "Key missed receiver"),
            near(pos(key, "Y"), n(end.y), "Key did not rise"),
            K::Verb {
                verb: "pass_test".into(),
                args: vec![],
            },
        ],
    );
    game.active_scene_mut().add_actor(witness);
    rig.verify(&game, REQUIRED)?;
    Ok((game, rig))
}
