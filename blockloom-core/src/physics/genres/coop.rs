//! The LAN co-op sample builds the same four-seat game in either dimension.
use super::*;
use crate::multiplayer::players;
use crate::physics::MaterialLibrary;

// Empty seats park outside the arena. Hidden colliders still block other players.
fn seat_presence(actor: &mut Actor, seat: u8, spawn: [f32; 3], park: [f32; 3]) {
    let number = (seat + 1).to_string();
    let go = |[x, y, z]: [f32; 3]| K::GoTo {
        x: num(x.into()),
        y: num(y.into()),
        z: num(z.into()),
    };
    let leave = || vec![K::SetVisible { visible: false }, go(park)];
    let connected = Value::op(
        Op::from_name("PlayerConnected"),
        vec![num(f64::from(seat + 1))],
    );
    actor.graph.strands = vec![
        strand(
            0,
            vec![
                K::WhenPlayerJoins {
                    player: number.clone(),
                },
                go(spawn),
                K::SetVisible { visible: true },
            ],
        ),
        strand(
            320,
            [vec![K::WhenPlayerLeaves { player: number }], leave()].concat(),
        ),
        strand(
            640,
            vec![
                K::WhenSceneStarts,
                K::IfElse {
                    condition: connected,
                    then_body: body(vec![K::SetVisible { visible: true }]),
                    else_body: body(leave()),
                },
            ],
        ),
    ]
    .into_iter()
    .map(std::sync::Arc::new)
    .collect();
}

fn spawn(mode: Mode, seat: u8) -> [f32; 3] {
    let i = f32::from(seat) - 1.5;
    if mode.is_3d() {
        [2. * i, 1., 4.]
    } else {
        [100. * i, 0., 0.]
    }
}

fn park(mode: Mode, seat: u8) -> [f32; 3] {
    let i = f32::from(seat);
    if mode.is_3d() {
        [14. + 1.5 * i, 1., 0.]
    } else {
        [900. + 120. * i, 0., 0.]
    }
}

/// Each seat shares the host's camera settings and has its own player motor.
pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    let preset = if mode.is_3d() {
        PlayerPreset::ThirdPerson3d
    } else {
        PlayerPreset::TopDown2d
    };
    let (mut project, library, player) = start(name, mode, preset, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
        if !mode.is_3d() {
            scene.world.gravity = [0.; 3];
        }
        if let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") {
            player.components.placement_mut().position = spawn(mode, 0);
        }
    })?;
    project.multiplayer.enabled = true;
    project.multiplayer.max_guests = usize::from(GUESTS);
    project.multiplayer.announce = true;
    global(&mut project, "gems", 0.0);
    players::add_actions(&mut project)?;
    let scene = project.active_scene_mut();
    let host = scene
        .actors
        .iter_mut()
        .find(|a| a.id == player)
        .ok_or("the player went missing")?;
    seat_presence(host, 0, spawn(mode, 0), park(mode, 0));
    let host = host.clone();
    let mut names = vec![host.name.clone()];
    for seat in 1..=GUESTS {
        let mut guest = players::guest_actor(&host, seat)?;
        let spawn = spawn(mode, seat);
        guest.components.placement_mut().position = spawn;
        // Hidden and out of the way until someone plays them.
        guest.components.set_visible(false);
        seat_presence(&mut guest, seat, spawn, park(mode, seat));
        names.push(guest.name.clone());
        scene.add_actor(guest);
    }
    let gems = if mode.is_3d() {
        courtyard(scene, &library)?
    } else {
        arena(scene, &library)?
    };
    for at in gems {
        let look = if mode.is_3d() {
            Visual::Sphere {
                color: "#4CC9F0".into(),
                radius: 0.36,
            }
        } else {
            Visual::Circle {
                color: "#4CC9F0".into(),
                radius: 10.,
            }
        };
        let mut gem = actor_at("Gem", look, at);
        gem.graph.variables.push(VariableDef {
            name: "taken".into(),
            value: Evaluated::Number(0.),
        });
        gem.graph.strands = names
            .iter()
            .enumerate()
            .map(|(i, who)| {
                let collect = vec![
                    K::SetVariable {
                        name: "taken".into(),
                        value: num(1.),
                    },
                    K::ChangeVariable {
                        name: "gems".into(),
                        value: num(1.),
                    },
                    K::If {
                        condition: op(Op::Eq, vec![var("gems"), num(4.)]),
                        body: body(vec![K::Broadcast {
                            name: "all gems".into(),
                        }]),
                    },
                    K::DeleteActor {
                        target: Value::text(""),
                    },
                ];
                strand(
                    320 * i as i32,
                    vec![
                        K::WhenCollision {
                            with: who.clone(),
                            phase: crate::physics::ContactPhase::Enter,
                            scope: Default::default(),
                        },
                        K::If {
                            condition: op(Op::Eq, vec![var("taken"), num(0.)]),
                            body: body(collect),
                        },
                    ],
                )
                .into()
            })
            .collect();
        place(scene, &library, gem, None, true)?;
    }
    // The join screen: what to press, and who is here.
    let verb = |name: &str| {
        Value::op(
            Op::from_name(crate::verbs::OPERATOR),
            vec![Value::text(name)],
        )
    };
    let mut lobby = if mode.is_3d() {
        actor_at("Lobby", cuboid("#53677E", [3., 0.45, 0.3]), [0., 2.5, -9.5])
    } else {
        actor_at("Lobby", rect("#2B2D42", 1., 1.), [0., 250., 1.])
    };
    // Only send the label again when a player or a nearby game changes.
    lobby.graph.variables.push(VariableDef {
        name: "last message".into(),
        value: Evaluated::Text(String::new()),
    });
    let say = |text: Value| K::If {
        condition: op(Op::Neq, vec![var("last message"), text.clone()]),
        body: body(vec![
            K::SetVariable {
                name: "last message".into(),
                value: text,
            },
            K::Say {
                text: var("last message"),
            },
        ]),
    };
    lobby.graph.strands = vec![
        strand(
            0,
            vec![
                K::WhenKeyPressed {
                    key: "h".to_string(),
                },
                K::If {
                    condition: op(Op::Not, vec![verb("hosting_lan")]),
                    body: body(vec![K::Verb {
                        verb: "host_lan".to_string(),
                        args: Vec::new(),
                    }]),
                },
            ],
        ),
        strand(
            320,
            vec![
                K::WhenKeyPressed {
                    key: "j".to_string(),
                },
                K::Verb {
                    verb: "join_lan".to_string(),
                    args: vec![Value::text("1")],
                },
            ],
        ),
        strand(
            640,
            vec![
                K::WhenSceneStarts,
                K::Forever {
                    body: body(vec![K::IfElse {
                        condition: verb("hosting_lan"),
                        then_body: body(vec![say(op(
                            Op::Join,
                            vec![
                                Value::text("Players: "),
                                Value::op(Op::from_name("PlayerCount"), Vec::new()),
                            ],
                        ))]),
                        else_body: body(vec![K::IfElse {
                            condition: op(Op::Gt, vec![verb("lan_game_count"), num(0.0)]),
                            then_body: body(vec![say(op(
                                Op::Join,
                                vec![
                                    Value::text("Join (J)  "),
                                    Value::op(
                                        Op::from_name(crate::verbs::OPERATOR),
                                        vec![Value::text("lan_game_name"), num(1.0)],
                                    ),
                                ],
                            ))]),
                            else_body: body(vec![say(Value::text(
                                "Multiplayer   Host (H) or join (J)",
                            ))]),
                        }]),
                    }]),
                },
            ],
        ),
    ]
    .into_iter()
    .map(std::sync::Arc::new)
    .collect();
    scene.add_actor(lobby);
    for actor in &mut scene.actors {
        if names.contains(&actor.name) {
            actor.graph.strands.push(
                strand(
                    960,
                    vec![
                        K::WhenMessage {
                            name: "all gems".into(),
                        },
                        K::Say {
                            text: Value::text("All four gems!"),
                        },
                    ],
                )
                .into(),
            );
        }
    }
    Ok(finish(project, library))
}

fn arena(scene: &mut Scene, library: &MaterialLibrary) -> Result<[[f32; 3]; 4], String> {
    scene.add_actor(actor_at(
        "Floor",
        rect("#2B2D42", 760.0, 560.0),
        [0.0, 0.0, -1.0],
    ));
    for (at, size) in [
        ([0.0, 290.0], [780.0, 20.0]),
        ([0.0, -290.0], [780.0, 20.0]),
        ([-390.0, 0.0], [20.0, 600.0]),
        ([390.0, 0.0], [20.0, 600.0]),
    ] {
        place(
            scene,
            library,
            actor_at(
                "Wall",
                rect("#8D99AE", size[0], size[1]),
                [at[0], at[1], 0.0],
            ),
            None,
            false,
        )?;
    }
    Ok([
        [220., 160., 0.],
        [-260., 200., 0.],
        [260., -200., 0.],
        [-240., -180., 0.],
    ])
}

fn courtyard(scene: &mut Scene, library: &MaterialLibrary) -> Result<[[f32; 3]; 4], String> {
    let mut solid = |name, color, at, size| {
        place(
            scene,
            library,
            actor_at(name, cuboid(color, size), at),
            None,
            false,
        )
    };
    solid("Floor", "#33475B", [0., -0.25, 0.], [20., 0.5, 20.])?;
    solid("Waiting area", "#33475B", [16., -0.25, 0.], [8., 0.5, 3.])?;
    for side in [-1., 1.] {
        solid("Wall", "#637D96", [10. * side, 1.25, 0.], [0.5, 2.5, 20.])?;
        solid("Wall", "#637D96", [0., 1.25, 10. * side], [20., 2.5, 0.5])?;
        solid("Plinth", "#B65E41", [6. * side, 0.4, -6.], [4., 0.8, 4.])?;
        for i in 1..4 {
            let h = 0.2 * i as f32;
            solid(
                "Step",
                "#DF8950",
                [6. * side, h / 2., -0.5 - i as f32],
                [4., h, 1.],
            )?;
        }
    }
    Ok([
        [-6., 1.65, -6.],
        [6., 1.65, -6.],
        [-3., 0.85, -1.],
        [3., 0.85, -1.],
    ])
}
