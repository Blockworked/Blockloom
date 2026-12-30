//! A water lift with a real cargo sensor, a porous tile and a kiln.

use super::super::genres::{actor_at, body, cuboid, finish, global, num, op, place, strand, var};
use super::living::{act, join, key, read, write};
use crate::blocks::{InstructionKind as K, Strand, VariableDef};
use crate::components::{ActorComponent, CameraAttach};
use crate::material::SurfaceMaterial;
use crate::matter::{Binding, FieldSpec, Response};
use crate::physics::{
    BodyType, ColliderShape, ColliderSpec, ContactPhase, ContactScope, MaterialLibrary,
    RigidbodySpec,
};
use crate::project::{Actor, Project, Scene};
use crate::scene::{Mode, Visual};
use crate::terrain::{MIN_RESOLUTION, TerrainSpec};
use crate::ui::{UiAnchor, UiProp, UiScale};
use crate::value::{Evaluated, Op, Value};
use serde_json::json;

const PIPE: &str = "#386373";
const BRASS: &str = "#E8A358";
const TRIM: &str = "#F2E5C9";
const BLUE: &str = "#14B2DD";
const BASE: &str = "#244556";
const BANK: &str = "#C7794D";
const YARD: &str = "yard";
const POROUS: &str = "@bank";
const CONTROLS: [(&str, &str, &str, &str); 4] = [
    ("v", "valve", "V  Open valve", "V  Shut valve"),
    ("d", "dig", "D  Cut bank", "D  Fill cut"),
    ("h", "heat", "H  Heat clay", "H  Cool clay"),
    ("r", "return", "R  Pump back", "R  Stop pump"),
];

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("The water lift needs 3D physics: create a 3D project".into());
    }
    let mut project = Project::starter(name, mode);
    let library = project.physics.materials.clone();
    global(&mut project, "cargo raised", 0.);
    global(&mut project, "delivered", 0.);
    let mut spec = FieldSpec::demo();
    // The clay darkens at 500 drops and slumps into the channel above 700.
    spec.links[1].rate = 20;
    spec.links[1].watch = "bank".into();
    spec.links[1].when = Response::Intact;
    spec.cells[2].strength = 1800;
    let scene = project.active_scene_mut();
    scene.actors.clear();
    scene.world.background = "#193545".into();
    scene.world.camera.look_at = [0., 1., 0.];
    scene.world.camera.position = [4.0, 12.8, 16.5];
    scene.world.interface.scale = UiScale::ScaleWithSize;
    scene.world.interface.reference_size = [896., 504.];
    scene.world.lighting.light_direction = [-7., 13., 9.];
    scene.world.lighting.light_color = "#FFF1DB".into();
    scene.world.lighting.ambient_color = "#C5E9FF".into();
    scene.world.lighting.ambient_brightness = 540.;
    scene.world.lighting.ao_enabled = true;
    scene.add_actor(controls(scene.world.camera.look_at));
    survey(scene, &library, &mut spec)?;
    yard(scene, &library)?;
    for (name, cell, x) in [("Reservoir", "left", -3.4), ("Basin", "right", 3.4)] {
        let water = vessel(scene, name, x);
        spec.bindings.push(bind(water, cell, "water", 2800, 10000));
    }
    gate(scene);
    bank(scene, &library, &mut spec)?;
    lift(scene, &library, &mut spec)?;
    project.living = serde_json::from_value(json!({
        "enabled": true, "saves": "asked",
        "clock": {"tick_millis": 50},
        "regions": [{"id": YARD, "fields": {"valve": 0, "dig": 0, "heat": 0, "return": 0}}]
    }))
    .map_err(|error| error.to_string())?;
    project.living.materials = Some(spec);
    Ok(finish(project, library))
}

fn bind(actor: String, cell: &str, property: &str, dy: i32, full: i64) -> Binding {
    Binding {
        actor,
        cell: cell.into(),
        property: property.into(),
        full,
        travel_mm: [0, dy, 0],
    }
}

fn block(name: &str, color: &str, size: [f32; 3], at: [f32; 3]) -> Actor {
    actor_at(name, cuboid(color, size), at)
}

fn yard(scene: &mut Scene, library: &MaterialLibrary) -> Result<(), String> {
    let ground = scene.add_actor(block(
        "Ground",
        "#99AD79",
        [12.6, 0.28, 7.9],
        [0., -0.14, 0.],
    ));
    // Leave slots for the three plungers and for the survey heightfield.
    for [x0, x1, z0, z1] in [
        [-6.3, 6.3, -3.95, 0.30],
        [-6.3, -0.45, 0.30, 1.25],
        [1.41, 6.3, 0.30, 1.25],
        [-6.3, -4.17, 1.25, 3.25],
        [-2.63, -1.5, 1.25, 3.25],
        [1.5, 5.04, 1.25, 3.25],
        [-6.3, 6.3, 3.25, 3.95],
    ] {
        let mut floor = ColliderSpec::new(ColliderShape::Box {
            size: [x1 - x0, 0.28, z1 - z0],
        });
        floor.center = [(x1 + x0) * 0.5, 0., (z1 + z0) * 0.5];
        scene.add_collider(&ground, floor, library)?;
    }
    for (name, color, size, at) in [
        ("Stone", "#8C6453", [12.5, 0.65, 7.8], [0., -0.60, 0.]),
        ("Plinth", BASE, [12.1, 0.28, 7.4], [0., -1.06, 0.]),
        ("Canal bed", "#768D91", [11.6, 0.08, 3.63], [0., 0., -1.70]),
        ("Work apron", "#C0AF91", [10.7, 0.075, 2.8], [0., 0., 2.0]),
    ] {
        scene.add_actor(block(name, color, size, at));
    }
    for (x, z, s) in [
        (-5.72, 0.87, 1.),
        (-5.57, 2., 0.68),
        (5.72, -0.07, 0.78),
        (5.74, -2.9, 1.24),
    ] {
        scene.add_actor(block(
            "Pine trunk",
            "#9F5D37",
            [0.22, 0.66, 0.22],
            [x, 0.33, z],
        ));
        for (n, color) in ["#247460", "#3D9D6C", "#74BA78"].into_iter().enumerate() {
            let width = (1.16 - 0.27 * n as f32) * s;
            let mut crown = block(
                "Pine boughs",
                color,
                [width, 0.64 * s, width],
                [x, 0.53 + (0.32 + n as f32 * 0.56) * s, z],
            );
            crown.components.placement_mut().rotation[1] = 24. + n as f32 * 22.;
            scene.add_actor(crown);
        }
    }
    Ok(())
}

fn survey(
    scene: &mut Scene,
    library: &MaterialLibrary,
    spec: &mut FieldSpec,
) -> Result<(), String> {
    let mut plot = Actor::blank("Survey plot", Mode::ThreeD);
    plot.components.remove("Look");
    plot.components.placement_mut().position = [5.67, 0.07, 2.25];
    let mut terrain = TerrainSpec {
        size: [1.26, 2.],
        height: 0.8,
        resolution: MIN_RESOLUTION,
        ..Default::default()
    };
    terrain.layers[0].name = "Loam".into();
    terrain.layers[0].color = "#95B55D".into();
    plot.components.insert(ActorComponent::Terrain { terrain });
    spec.terrain_supports.push(scene.add_actor(plot));

    // A loose weight reads the sculpted support through contact alone.
    let weight = scene.add_actor(actor_at(
        "Survey weight",
        Visual::Sphere {
            radius: 0.22,
            color: "#F14642".into(),
        },
        [5.67, 1.22, 2.25],
    ));
    let mut body = RigidbodySpec::default();
    body.constraints.freeze_position = [true, false, true];
    scene.set_rigidbody(&weight, body, library)?;
    scene.add_collider(&weight, ColliderSpec::from_look(), library)?;
    for i in 0..6 {
        scene.add_actor(block(
            "Survey staff",
            if i % 2 == 0 { TRIM } else { BASE },
            [0.15, 0.2, 0.16],
            [6.08, 0.17 + i as f32 * 0.2, 2.25],
        ));
    }
    Ok(())
}

fn vessel(scene: &mut Scene, name: &str, x: f32) -> String {
    // The floor masks the empty part of the sliding column.
    let mut water = block(name, BLUE, [3.55, 2.8, 2.94], [x, -1.38, -1.7]);
    water.components.insert(ActorComponent::Material {
        material: SurfaceMaterial {
            roughness: 0.24,
            ..Default::default()
        },
        source: None,
    });
    let id = scene.add_actor(water);
    scene.add_actor(block(
        "Tank back",
        PIPE,
        [3.9, 2.94, 0.16],
        [x, 1.51, -3.26],
    ));
    for side in [-1., 1.] {
        let edge = x + 1.85 * side;
        scene.add_actor(block(
            "Tank side",
            PIPE,
            [0.14, 2.95, 3.2],
            [edge, 1.51, -1.70],
        ));
        scene.add_actor(block(
            "Tank rim",
            TRIM,
            [0.22, 0.15, 3.32],
            [edge, 3.04, -1.70],
        ));
        scene.add_actor(block(
            "Gauge rail",
            BASE,
            [0.23, 2.98, 0.22],
            [edge, 1.52, -0.12],
        ));
    }
    for y in [0.12, 3.04] {
        scene.add_actor(block(
            "Window sill",
            TRIM,
            [3.94, 0.16, 0.20],
            [x, y, -0.12],
        ));
    }
    for n in 1..=9 {
        scene.add_actor(block(
            "Water gauge",
            TRIM,
            [if n == 5 { 0.54 } else { 0.27 }, 0.05, 0.08],
            [x + x.signum() * 1.69, 0.02 + 0.28 * n as f32, 0.02],
        ));
    }
    id
}

fn gate(scene: &mut Scene) {
    scene.add_actor(block(
        "Sluice pipe",
        BRASS,
        [3.1, 0.56, 0.56],
        [0., 1.38, -1.7],
    ));
    for x in [-1.27, 1.27] {
        scene.add_actor(block("Flange", BASE, [0.24, 0.78, 0.78], [x, 1.38, -1.7]));
    }
    scene.add_actor(block(
        "Valve body",
        PIPE,
        [0.94, 1.8, 0.94],
        [0., 1.89, -1.70],
    ));
    for n in 0..8 {
        let a = n as f32 * 45.;
        let (s, c) = a.to_radians().sin_cos();
        let mut rim = block(
            "Hand wheel",
            "#F36641",
            [0.82, 0.16, 0.21],
            [0.91 * s, 2.60 + 0.91 * c, -1.03],
        );
        rim.components.placement_mut().rotation[2] = -a;
        scene.add_actor(rim);
    }
    let mut lever = block("Valve", TRIM, [0.20, 1.81, 0.16], [0., 2.6, -1.03]);
    lever.push_strand(strand(
        0,
        vec![
            K::WhenStarted,
            K::Forever {
                body: body(vec![
                    K::SetRotation {
                        axis: crate::scene::Axis::Z,
                        degrees: op(Op::Mul, vec![num(90.), field("open", "@right")]),
                    },
                    wait(0.015),
                ]),
            },
        ],
    ));
    scene.add_actor(lever);
    scene.add_actor(block(
        "Spindle",
        BRASS,
        [0.40, 0.40, 0.55],
        [0., 2.60, -1.13],
    ));
}

fn tint_when(actor: &mut Actor, property: &str, active: &str) {
    let color = |tint: &str| K::SetColor {
        color: Value::text(tint),
    };
    let initial = actor.visual().and_then(|v| v.color()).unwrap().to_owned();
    actor.push_strand(strand(
        0,
        vec![
            K::WhenStarted,
            K::Forever {
                body: body(vec![
                    K::WaitUntil {
                        condition: field(property, POROUS),
                    },
                    color(active),
                    K::WaitUntil {
                        condition: equals(field(property, POROUS), 0.),
                    },
                    color(&initial),
                ]),
            },
        ],
    ));
}

fn bank(scene: &mut Scene, library: &MaterialLibrary, spec: &mut FieldSpec) -> Result<(), String> {
    for (name, color, size, at) in [
        ("Bank curb", BASE, [3.32, 0.24, 2.28], [0., 0.14, 2.24]),
        ("Kiln hearth", BASE, [2.12, 0.48, 2.08], [-3.4, 0.28, 2.18]),
        ("Heater line", BRASS, [1.4, 0.31, 0.42], [-1.95, 0.35, 2.18]),
    ] {
        scene.add_actor(block(name, color, size, at));
    }
    for (name, size, at) in [
        ("Dam channel", [1.45, 0.19, 1.52], [0.48, 0.13, 0.69]),
        ("Dam intake", [1.9, 0.19, 0.43], [1.67, 0.13, 0.22]),
    ] {
        let mut channel = block(name, PIPE, size, at);
        tint_when(&mut channel, "open", BLUE);
        scene.add_actor(channel);
    }
    let mut clay = block("Clay", BANK, [2.89, 1.08, 1.90], [0., 0.64, 2.24]);
    // The open dam fills the floor slot flush with the surrounding ground.
    let dam = block("Dam", "#96704F", [1.86, 1.20, 0.95], [0.48, 0.67, 0.775]);
    let mut kiln = block("Kiln", "#67443F", [1.46, 1.44, 1.44], [-3.4, -0.08, 2.18]);
    tint_when(&mut clay, "wet", "#663E36");
    tint_when(&mut kiln, "hot", "#FF5728");
    for (actor, property, travel) in [
        (clay, "failed", -350),
        (dam, "open", -1270),
        (kiln, "hot", 650),
    ] {
        let id = place(scene, library, actor, Some(BodyType::Kinematic), false)?;
        spec.bindings.push(bind(id, "bank", property, travel, 1));
    }
    for x in [-4.29, -2.51] {
        for y in [0.73, 1.17] {
            scene.add_actor(block(
                "Kiln brick",
                if y > 1. { TRIM } else { BANK },
                [0.29, 0.41, 1.82],
                [x, y, 2.18],
            ));
        }
    }
    for n in 0..4 {
        scene.add_actor(block(
            "Grate",
            BASE,
            [1.66, 0.09, 0.14],
            [-3.4, 1.39, 1.48 + 0.46 * n as f32],
        ));
    }
    Ok(())
}

fn lift(scene: &mut Scene, library: &MaterialLibrary, spec: &mut FieldSpec) -> Result<(), String> {
    let deck = block("Lift", "#D77639", [2.47, 0.32, 2.19], [3.4, 0.23, 2.12]);
    let lift = place(scene, library, deck, Some(BodyType::Kinematic), false)?;
    spec.bindings
        .push(bind(lift, "right", "water", 2800, 10000));

    // Vertical guides constrain the parcel. Gravity and the deck supply all its motion.
    let cargo = scene.add_actor(block(
        "Parcel",
        "#FFD35F",
        [1.22, 0.90, 1.06],
        [3.4, 0.87, 2.12],
    ));
    let mut body = RigidbodySpec::default();
    body.constraints.freeze_position = [true, false, true];
    body.constraints.freeze_rotation = [true; 3];
    scene.set_rigidbody(&cargo, body, library)?;
    scene.add_collider(&cargo, ColliderSpec::from_look(), library)?;
    for x in [3.06, 3.74] {
        let mut strap = block(
            "Parcel strap",
            "#90472B",
            [0.10, 0.912, 1.072],
            [x, 0.87, 2.12],
        );
        strap.components.set_parent(&cargo);
        scene.add_actor(strap);
    }
    let mut sensor = block(
        "Delivery sensor",
        "#58E49F",
        [2.26, 0.42, 1.38],
        [3.4, 2.47, 2.12],
    );
    sensor.components.set_visible(false);
    for (at, phase, raised) in [(0, ContactPhase::Enter, 1.), (340, ContactPhase::Exit, 0.)] {
        sensor.push_strand(strand(
            at,
            vec![
                K::WhenCollision {
                    with: "Parcel".into(),
                    phase,
                    scope: ContactScope::Trigger,
                },
                assign("cargo raised", raised),
            ],
        ));
    }
    place(scene, library, sensor, None, true)?;
    for x in [2., 4.8] {
        scene.add_actor(block("Guide", PIPE, [0.21, 2.50, 0.30], [x, 1.29, 2.14]));
        scene.add_actor(block(
            "Delivery mark",
            "#54F6A2",
            [0.45, 0.19, 0.46],
            [x, 2.26, 2.14],
        ));
        scene.add_actor(block("Cap", TRIM, [0.34, 0.13, 0.36], [x, 2.57, 2.14]));
    }
    Ok(())
}

fn field(property: &str, location: &str) -> Value {
    read("living_field", &[property, location])
}

fn set(property: &str, value: Value) -> K {
    act(
        "living_set",
        vec![Value::text(property), Value::text(YARD), value],
    )
}

fn assign(name: &str, value: f64) -> K {
    K::SetVariable {
        name: name.into(),
        value: num(value),
    }
}

fn wait(seconds: f64) -> K {
    K::Wait {
        duration: num(seconds),
    }
}

fn tell(name: &str) -> K {
    K::Broadcast { name: name.into() }
}

fn prop(name: &str, prop: UiProp, value: Value) -> K {
    K::SetUiProp {
        element: Value::text(name),
        prop,
        value,
    }
}

fn when(test: Value, yes: Vec<K>, no: Vec<K>) -> K {
    K::IfElse {
        condition: test,
        then_body: body(yes),
        else_body: body(no),
    }
}

fn equals(value: Value, n: f64) -> Value {
    op(Op::Eq, vec![value, num(n)])
}

fn controls(at: [f32; 3]) -> Actor {
    let mut keeper = Actor::blank("Sluice controls", Mode::ThreeD);
    keeper.graph.variables.push(VariableDef {
        name: "prompt".into(),
        value: Evaluated::Text(String::new()),
    });
    keeper.components.remove("Look");
    keeper.components.placement_mut().position = at;
    keeper.components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            fov: 33.5,
            ..Default::default()
        },
    });
    let mut show = vec![K::WhenStarted];
    for (name, y, size) in [("Task", 12., 16.), ("Readings", 46., 14.)] {
        show.extend([
            K::ShowLabel {
                element: Value::text(name),
                text: Value::text(""),
                anchor: UiAnchor::Top,
                x: num(0.),
                y: num(y),
                width: num(552.),
                height: num(33.),
                parent: Value::text(""),
            },
            prop(name, UiProp::Background, Value::text("#0D2030EB")),
            prop(name, UiProp::TextColor, Value::text("#F0F8FF")),
            prop(name, UiProp::TextSize, num(size)),
            prop(name, UiProp::Padding, num(6.)),
        ]);
    }
    let mut update = vec![write(
        "Readings",
        join(vec![
            Value::text("Left "),
            field("water", "@left"),
            Value::text("  Right "),
            field("water", "@right"),
            Value::text("  Clay "),
            field("water", POROUS),
            Value::text("  Load "),
            field("stress", POROUS),
            Value::text("  Heat "),
            field("heat", POROUS),
        ]),
    )];
    // Tint the meter from the accepted water itself, including while draining.
    let meter = |color| prop("Readings", UiProp::Background, Value::text(color));
    update.push(when(
        op(Op::Gt, vec![field("water", "@right"), num(0.)]),
        vec![meter("#115476")],
        vec![meter("#0D2030")],
    ));
    update.extend(objective());
    for (i, (letter, name, off, on)) in CONTROLS.into_iter().enumerate() {
        let column = i as i32 * 420;
        keeper.push_strand(key(column, letter, vec![tell(name)]));
        let mut click = strand(
            column,
            vec![
                K::WhenUiClicked {
                    element: name.into(),
                },
                tell(name),
            ],
        );
        click.y = 140;
        keeper.push_strand(click);
        let mut toggle = vec![
            K::WhenMessage { name: name.into() },
            K::If {
                condition: op(
                    Op::And,
                    vec![
                        field("return", YARD),
                        equals(field("water", "@left"), 10000.),
                    ],
                ),
                body: body(vec![assign("delivered", 0.)]),
            },
        ];
        if name == "return" {
            toggle.extend(["valve", "dig", "heat"].map(|field| set(field, num(0.))));
        } else {
            toggle.push(set("return", num(0.)));
        }
        toggle.push(set(name, op(Op::Sub, vec![num(1.), field(name, YARD)])));
        let mut stack = strand(column, toggle);
        stack.y = 280;
        keeper.push_strand(stack);
        show.extend([
            K::ShowButton {
                element: Value::text(name),
                label: Value::text(off),
                anchor: UiAnchor::Bottom,
                x: num((i as f64 - 1.5) * 140.),
                y: num(-14.),
                width: num(132.),
                height: num(40.),
                parent: Value::text(""),
            },
            prop(name, UiProp::TextColor, Value::text("#FFFFFF")),
            prop(name, UiProp::TextSize, num(14.)),
            prop(name, UiProp::Padding, num(5.)),
        ]);
        let button = |label: &str, color: &str| {
            vec![
                write(name, Value::text(label)),
                prop(name, UiProp::Background, Value::text(color)),
            ]
        };
        update.push(when(
            field(name, YARD),
            button(on, "#176FB6"),
            button(off, "#0D2030"),
        ));
        if name == "dig" {
            update.push(when(
                field("failed", POROUS),
                button("D  Sealed", "#664134"),
                vec![],
            ));
        }
    }
    // Refresh the controls on the next 60 Hz tick.
    update.push(wait(0.015));
    show.push(K::Forever { body: body(update) });
    keeper.push_strand(strand(1800, show));
    keeper.push_strand(playtest());
    keeper
}

fn objective() -> Vec<K> {
    // Later milestones win. Publish one prompt after checking all of them.
    let guide = |text: &str| K::SetVariable {
        name: "prompt".into(),
        value: Value::text(text),
    };
    let mut next = vec![guide("Open the valve to lift the gold parcel.")];
    for (condition, text) in [
        (field("valve", YARD), "Lift the parcel to the green marks."),
        (var("cargo raised"), "Cut the bank to soak the clay."),
        (
            op(Op::And, vec![var("cargo raised"), field("dig", YARD)]),
            "Let the clay absorb 500 drops.",
        ),
        (
            op(Op::And, vec![var("cargo raised"), field("wet", POROUS)]),
            "Wet clay. Keep the cut open until load passes 900.",
        ),
        (
            op(Op::And, vec![var("cargo raised"), field("failed", POROUS)]),
            "The bank sealed the cut. Heat the wet clay.",
        ),
        (
            op(
                Op::And,
                vec![
                    var("cargo raised"),
                    op(Op::And, vec![field("failed", POROUS), field("heat", YARD)]),
                ],
            ),
            "Heating the wet clay. Reach 1250 heat.",
        ),
    ] {
        next.push(K::If {
            condition,
            body: body(vec![guide(text)]),
        });
    }
    let ready = op(
        Op::And,
        vec![
            var("cargo raised"),
            op(Op::And, vec![field("failed", POROUS), field("hot", POROUS)]),
        ],
    );
    next.extend([
        K::If {
            condition: op(Op::And, vec![ready, equals(field("return", YARD), 0.)]),
            body: body(vec![assign("delivered", 1.)]),
        },
        K::If {
            condition: var("delivered"),
            body: body(vec![guide("Delivery made. Pump the water home.")]),
        },
        K::If {
            condition: field("return", YARD),
            body: body(vec![guide("Pumping water back to the left tank.")]),
        },
        K::If {
            condition: op(
                Op::And,
                vec![
                    field("return", YARD),
                    equals(field("water", "@left"), 10000.),
                ],
            ),
            body: body(vec![when(
                var("delivered"),
                vec![guide("Cycle complete! Open the valve to play again.")],
                vec![guide("Water returned. Open the valve to play again.")],
            )]),
        },
        write("Task", var("prompt")),
    ]);
    next
}

fn playtest() -> Strand {
    let expect =
        |condition: Value, message: &str| act("expect", vec![condition, Value::text(message)]);
    let height = |actor: &str| {
        op(
            Op::from_name("ActorPosition"),
            vec![Value::text(actor), Value::text("Y")],
        )
    };
    let above = |actor: &str, y| op(Op::Gt, vec![height(actor), num(y)]);
    let below = |actor: &str, y| op(Op::Gt, vec![num(y), height(actor)]);
    let total = || {
        op(
            Op::Add,
            vec![
                field("water", "@left"),
                op(
                    Op::Add,
                    vec![field("water", "@right"), field("water", POROUS)],
                ),
            ],
        )
    };
    strand(
        4300,
        vec![
            K::WhenTestRuns {
                name: "Raise the parcel and return every drop".into(),
            },
            wait(0.15),
            expect(
                equals(field("water", "@left"), 10000.),
                "Start with the left tank full",
            ),
            expect(above("Reservoir", 1.4), "The full tank did not rise"),
            expect(
                equals(var("cargo raised"), 0.),
                "The parcel started at the high sensor",
            ),
            tell("valve"),
            wait(2.45),
            expect(above("Basin", -0.1), "The right water column stayed low"),
            expect(above("Parcel", 1.8), "The deck left the parcel behind"),
            expect(var("cargo raised"), "The parcel never reached the sensor"),
            expect(
                above("Survey weight", 0.24),
                "The survey weight lost support",
            ),
            expect(
                below("Survey weight", 0.34),
                "Sculpted terrain raised the survey weight",
            ),
            expect(equals(field("water", POROUS), 0.), "The closed dam leaked"),
            expect(equals(total(), 10000.), "Water went missing during lift"),
            tell("dig"),
            wait(1.45),
            expect(field("open", POROUS), "The cut never opened"),
            expect(below("Dam", -0.5), "The dam still blocks the channel"),
            expect(field("wet", POROUS), "The clay stayed dry"),
            expect(
                equals(field("failed", POROUS), 0.),
                "The wet bank sank early",
            ),
            tell("heat"),
            wait(1.65),
            expect(field("failed", POROUS), "The bank kept its full strength"),
            expect(
                equals(field("open", POROUS), 0.),
                "The failed bank left the channel open",
            ),
            expect(above("Dam", 0.65), "The dam did not close"),
            expect(below("Clay", 0.31), "The clay did not sink"),
            expect(field("hot", POROUS), "The kiln stayed cold"),
            expect(above("Kiln", 0.55), "The hot kiln stayed down"),
            expect(
                var("delivered"),
                "Delivery needs the parcel, wet clay and heat together",
            ),
            expect(equals(total(), 10000.), "Water went missing in the clay"),
            tell("return"),
            wait(3.5),
            expect(
                equals(field("water", "@left"), 10000.),
                "The return pump left water behind",
            ),
            expect(equals(field("wet", POROUS), 0.), "The clay stayed wet"),
            expect(equals(field("hot", POROUS), 0.), "The kiln stayed hot"),
            expect(below("Parcel", 1.), "The parcel did not come down"),
            expect(
                equals(var("cargo raised"), 0.),
                "The parcel stayed at the high sensor",
            ),
            act("pass_test", vec![]),
        ],
    )
}
