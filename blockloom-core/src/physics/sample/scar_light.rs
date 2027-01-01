//! Scar light (Research study 554): a dark workshop where a strip of warm
//! light lies on the wall, and the hot impact scar on a turning moon that it
//! comes from. The moon is an actor, a luminous body, and the scar is what glows
//! on it. The workshop, the orbit camera and the outpost beyond the moon each see it from
//! where they stand, and every view is only a camera changing place.

use super::super::genres::{actor_at, body, cuboid, finish, num, op, place, start, strand, var};
use super::super::presets::PlayerPreset;
use super::living::{act, join, key, label, read, write};
use super::ways::{forever, scripts, solid, wait};
use crate::blocks::{InstructionKind as K, Strand, VariableDef};
use crate::components::{ActorComponent, CameraAttach, CameraView, LightKind, LightSpec};
use crate::luminous::{GlowEvent, GlowSite, LuminousBody, Mark, Stroke};
use crate::material::SurfaceMaterial;
use crate::project::{Actor, Project, Scene};
use crate::scene::{Mode, TonemapName, Visual};
use crate::sky::SkyKind;
use crate::ui::{UiAnchor, UiProp};
use crate::value::{Evaluated, Op, Value};
use glam::{EulerRot, Quat, Vec3};
use std::sync::Arc;

/// The body with the scar.
pub const MOON: &str = "Moon";
/// What glows on it.
pub const SCAR: &str = "Impact";
/// The places it lights.
pub const WORKSHOP: &str = "Workshop";
pub const OUTPOST: &str = "Outpost";
/// Where the orbit camera stands.
pub const ORBIT: &str = "Orbit camera";

const COLOR: &str = "assets/textures/moon.png";
const BUMPS: &str = "assets/textures/moon-bumps.png";

pub(super) const FILES: [(&str, &[u8]); 2] = [
    (
        COLOR,
        include_bytes!("../../../../res/samples/scar-light/moon.png"),
    ),
    (
        BUMPS,
        include_bytes!("../../../../res/samples/scar-light/moon-bumps.png"),
    ),
];

/// Metres from the workshop to the moon, and the moon's radius: 8 degrees
/// across, sixteen times our own, so the scar is more than a few pixels.
const AWAY: f32 = 900.0;
const RADIUS: f32 = 63.0;
/// Degrees over the horizon. The moon's axis leans by as much, so the scar's
/// path runs straight across its face.
const UP: f32 = 18.0;
/// Seconds the moon takes to turn, and the scar to lose half its glow.
const TURN: f32 = 240.0;

fn towards_moon() -> Vec3 {
    let (sin, cos) = UP.to_radians().sin_cos();
    Vec3::new(0.0, sin, -cos)
}

/// The turn that faces a first-person camera along `to`, and its pitch.
fn facing(to: Vec3) -> (f32, f32) {
    let to = to.normalize();
    ((-to.x).atan2(-to.z).to_degrees(), to.y.asin().to_degrees())
}

fn matte(actor: &mut Actor, roughness: f32) {
    let material = SurfaceMaterial {
        roughness,
        ..SurfaceMaterial::default()
    };
    actor.components.insert(ActorComponent::Material {
        material,
        source: None,
    });
}

fn moon() -> Actor {
    let look = Visual::Sphere {
        color: "#FFFFFF".into(),
        radius: RADIUS,
    };
    let mut moon = actor_at(MOON, look, (towards_moon() * AWAY).to_array());
    moon.components.placement_mut().rotation = [UP, 0.0, 0.0];
    moon.components.insert(ActorComponent::Material {
        source: None,
        material: SurfaceMaterial {
            roughness: 1.0,
            albedo_texture: COLOR.into(),
            normal_texture: BUMPS.into(),
            ..SurfaceMaterial::default()
        },
    });
    moon.components.insert(ActorComponent::LuminousBody {
        body: Box::new(LuminousBody {
            period: TURN,
            events: vec![GlowEvent {
                id: "glow1".into(),
                name: SCAR.into(),
                // A little past facing the workshop when the game begins.
                strokes: vec![Stroke {
                    points: vec![[0.0, -160.0]],
                    width: 12.0,
                    ..Stroke::default()
                }],
                at: -40.0,
                nits: 30_000.0,
                half_life: TURN,
                falloff: 0.3,
                mark: Mark {
                    depth: 0.9,
                    ..Mark::default()
                },
                ..GlowEvent::default()
            }],
            ..LuminousBody::default()
        }),
    });
    moon
}

/// A lamp of its own. Nothing about the moon touches it.
fn lamp(scene: &mut Scene, name: &str, at: [f32; 3], color: &str, lumens: f32, range: f32) {
    let mut bulb = actor_at(
        name,
        Visual::Sphere {
            color: color.into(),
            radius: 0.07,
        },
        at,
    );
    bulb.components.insert(ActorComponent::Material {
        source: None,
        material: SurfaceMaterial {
            emissive: color.into(),
            emissive_energy: 3.0,
            ..SurfaceMaterial::default()
        },
    });
    bulb.components.remove("Body");
    scene.add_actor(bulb);
    let mut light = actor_at(
        &format!("{name} light"),
        cuboid(color, [0.1; 3]),
        [at[0], at[1] + 0.02, at[2]],
    );
    for part in ["Look", "Render", "Body"] {
        light.components.remove(part);
    }
    light.components.insert(ActorComponent::Light {
        light: LightSpec {
            kind: LightKind::Point,
            color: color.into(),
            intensity: lumens,
            range,
            ..LightSpec::default()
        },
    });
    scene.add_actor(light);
}

type Library = super::super::MaterialLibrary;

/// Walls, roof and door of the workshop, with a slit high in the wall that
/// faces the moon. All of it in metres about its middle.
fn workshop(scene: &mut Scene, library: &Library) -> Result<(), String> {
    let wall = "#8B8478";
    let dark = "#4A423A";
    let mut made = Vec::new();
    for (name, color, lo, hi) in [
        // Towards the moon: below, above and beside the slit.
        ("Front wall", wall, [-4.0, 0.0, -3.3], [4.0, 3.15, -3.0]),
        ("Front wall", wall, [-4.0, 3.5, -3.3], [4.0, 4.0, -3.0]),
        ("Front wall", wall, [-4.0, 3.15, -3.3], [-1.2, 3.5, -3.0]),
        ("Front wall", wall, [1.2, 3.15, -3.3], [4.0, 3.5, -3.0]),
        ("Matte wall", "#CFC8BC", [-4.0, 0.0, 3.0], [4.0, 4.0, 3.3]),
        ("Side wall", wall, [-4.3, 0.0, -3.3], [-4.0, 4.0, 3.3]),
        // The doorway is in the other side.
        ("Side wall", wall, [4.0, 0.0, -3.3], [4.3, 4.0, -0.9]),
        ("Side wall", wall, [4.0, 0.0, 0.5], [4.3, 4.0, 3.3]),
        ("Side wall", wall, [4.0, 2.2, -0.9], [4.3, 4.0, 0.5]),
        ("Roof", dark, [-4.6, 4.0, -3.6], [4.6, 4.25, 3.6]),
        ("Floor", "#5A5148", [-4.0, -0.02, -3.0], [4.3, 0.03, 3.0]),
        // Things to work at.
        (
            "Bench top",
            "#7A5A3C",
            [-3.9, 0.86, -1.6],
            [-3.0, 0.94, 1.8],
        ),
        ("Bench leg", dark, [-3.85, 0.03, -1.5], [-3.7, 0.86, -1.35]),
        ("Bench leg", dark, [-3.2, 0.03, -1.5], [-3.05, 0.86, -1.35]),
        ("Bench leg", dark, [-3.85, 0.03, 1.55], [-3.7, 0.86, 1.7]),
        ("Bench leg", dark, [-3.2, 0.03, 1.55], [-3.05, 0.86, 1.7]),
        ("Vise", "#56616B", [-3.3, 0.94, 1.1], [-3.0, 1.16, 1.35]),
        ("Toolbox", "#8A3B2E", [-3.75, 0.94, 0.1], [-3.3, 1.2, 0.75]),
        ("Shelf", "#7A5A3C", [-4.0, 1.75, -1.6], [-3.65, 1.8, 1.8]),
        ("Tin", "#6C7A62", [-3.92, 1.8, -1.2], [-3.7, 2.08, -0.98]),
        ("Tin", "#7A6C4C", [-3.92, 1.8, -0.8], [-3.7, 2.0, -0.58]),
        ("Tin", "#56616B", [-3.92, 1.8, 0.9], [-3.68, 2.14, 1.14]),
        ("Locker", "#4F5B57", [2.7, 0.03, 2.35], [3.9, 2.1, 2.98]),
        ("Crate", "#6E5436", [2.6, 0.03, -2.9], [3.5, 0.85, -2.0]),
        ("Crate", "#7B6040", [2.75, 0.85, -2.8], [3.35, 1.4, -2.2]),
        ("Stool", dark, [-2.6, 0.45, -0.3], [-2.2, 0.52, 0.1]),
        (
            "Stool leg",
            dark,
            [-2.45, 0.03, -0.15],
            [-2.35, 0.45, -0.05],
        ),
    ] {
        solid(scene, library, name, color, lo, hi)?;
        made.push(name);
    }
    for actor in &mut scene.actors {
        if made.contains(&actor.name.as_str()) {
            matte(actor, if actor.name == "Vise" { 0.4 } else { 0.95 });
        }
    }
    lamp(
        scene,
        "Bench lamp",
        [-3.45, 1.35, -1.1],
        "#9CD3FF",
        60.0,
        6.0,
    );
    solid(
        scene,
        library,
        "Lamp post",
        "#56616B",
        [-3.49, 0.94, -1.14],
        [-3.41, 1.28, -1.06],
    )
}

/// The flat hill the workshop stands on, and what is out there to be lit.
fn hill(scene: &mut Scene, library: &Library) -> Result<(), String> {
    let mut top = actor_at(
        "Hill",
        cuboid("#77706A", [56.0, 8.0, 56.0]),
        [0.0, -4.02, 0.0],
    );
    matte(&mut top, 1.0);
    place(scene, library, top, None, false)?;
    // A low wall at the edge.
    for (lo, hi) in [
        ([-28.0, 0.0, -28.0], [28.0, 1.0, -27.4]),
        ([-28.0, 0.0, 27.4], [28.0, 1.0, 28.0]),
        ([-28.0, 0.0, -28.0], [-27.4, 1.0, 28.0]),
        ([27.4, 0.0, -28.0], [28.0, 1.0, 28.0]),
    ] {
        solid(scene, library, "Low wall", "#6B655F", lo, hi)?;
    }
    solid(
        scene,
        library,
        "White board",
        "#D8D4CC",
        [9.6, 0.55, 6.0],
        [12.4, 2.45, 6.1],
    )?;
    for x in [9.9, 12.0] {
        let (lo, hi) = ([x, 0.0, 6.1], [x + 0.1, 2.3, 6.18]);
        solid(scene, library, "Board post", "#4A423A", lo, hi)?;
    }
    for (name, color, lo, hi) in [
        ("Mast", "#8C9298", [-9.1, 0.0, -9.1], [-8.9, 7.0, -8.9]),
        (
            "Mast arm",
            "#8C9298",
            [-10.2, 6.0, -9.06],
            [-7.8, 6.12, -8.94],
        ),
        ("Tank", "#707A80", [-8.6, 0.0, -1.5], [-6.4, 2.2, 1.9]),
        ("Crate", "#6E5436", [9.8, 0.0, -2.4], [10.9, 1.1, -1.3]),
        ("Crate", "#7B6040", [10.2, 0.0, -1.0], [11.0, 0.8, -0.2]),
        ("Lantern post", "#4A423A", [5.6, 0.0, 2.4], [5.7, 1.5, 2.5]),
    ] {
        solid(scene, library, name, color, lo, hi)?;
    }
    for (i, (x, z, size)) in [
        (-15.0, -14.0, 1.6),
        (-4.0, -18.0, 0.9),
        (14.0, -16.0, 2.2),
        (20.0, -5.0, 1.2),
        (17.0, 9.0, 1.8),
        (-19.0, 3.0, 2.4),
        (3.0, -22.0, 2.8),
        (-23.0, -19.0, 3.0),
    ]
    .into_iter()
    .enumerate()
    {
        let turn = i as f32 * 47.0;
        let mut rock = actor_at(
            "Rock",
            cuboid("#7C756D", [size, size * 0.8, size * 1.2]),
            [x, size * 0.2, z],
        );
        rock.components.placement_mut().rotation = [turn * 0.4, turn, 12.0 + turn * 0.1];
        matte(&mut rock, 1.0);
        place(scene, library, rock, None, false)?;
    }
    lamp(scene, "Lantern", [5.65, 1.6, 2.45], "#B8FFC8", 160.0, 12.0);
    Ok(())
}

/// A camera that stands still, and takes over when `view` is asked for.
fn camera(name: &str, at: Vec3, look: Vec3, fov: f32, view: &str) -> Actor {
    // A camera's eye stands this far over its actor.
    let eye = Vec3::from(CameraAttach::default().offset);
    let at_actor = (at - eye).to_array();
    let mut actor = actor_at(name, cuboid("#4C97FF", [0.3; 3]), at_actor);
    actor.components.remove("Body");
    actor.components.set_visible(false);
    let (turn, pitch) = facing(look - at);
    actor.components.placement_mut().rotation = [0.0, turn, 0.0];
    scripts(
        &mut actor,
        vec![strand(
            0,
            vec![
                K::WhenMessage { name: view.into() },
                K::AttachComponent {
                    component: "Camera".into(),
                },
                K::SetCameraView {
                    view: CameraView::FirstPerson,
                },
                K::SetCameraPitch {
                    degrees: num(f64::from(pitch)),
                },
                K::SetCameraFov {
                    fov: num(f64::from(fov)),
                },
            ],
        )],
    );
    actor
}

/// The other side: as far beyond the moon as the workshop is before it.
fn outpost(scene: &mut Scene, library: &Library) -> Result<Vec3, String> {
    let at = towards_moon() * (AWAY * 2.0);
    let to = |offset: [f32; 3]| (at + Vec3::from(offset)).to_array();
    let parts = [
        (
            "Outpost rock",
            "#77706A",
            [0.0, -3.0, -8.0],
            [26.0, 6.0, 16.0],
        ),
        ("Outpost hut", "#8B8478", [-5.5, 1.3, -6.0], [4.0, 2.6, 3.6]),
        (
            "Outpost roof",
            "#4A423A",
            [-5.5, 2.7, -6.0],
            [4.4, 0.2, 4.0],
        ),
        ("Outpost tank", "#707A80", [6.4, 0.8, -4.4], [1.6, 1.6, 1.6]),
        (
            "Outpost mast",
            "#8C9298",
            [-3.0, 1.5, -1.0],
            [0.1, 3.0, 0.1],
        ),
    ];
    for (name, color, offset, size) in parts {
        let mut actor = actor_at(name, cuboid(color, size), to(offset));
        matte(&mut actor, 1.0);
        place(scene, library, actor, None, false)?;
    }
    // Turned half towards the moon and half towards its camera.
    let mut board = actor_at(
        "Outpost board",
        cuboid("#D8D4CC", [2.4, 1.7, 0.08]),
        to([2.9, 1.4, -0.9]),
    );
    board.components.placement_mut().rotation = [0.0, -62.0, 0.0];
    matte(&mut board, 1.0);
    place(scene, library, board, None, false)?;
    lamp(
        scene,
        "Outpost beacon",
        to([-3.0, 3.1, -1.0]),
        "#FF5A5A",
        120.0,
        9.0,
    );
    Ok(at)
}

fn site(actor: &mut Actor, radius: f32) {
    actor.components.insert(ActorComponent::GlowSite {
        site: GlowSite {
            radius,
            shadows: true,
        },
    });
}

/// Nothing to see: only the middle of a place.
fn middle(name: &str, at: Vec3, radius: f32) -> Actor {
    let mut actor = actor_at(name, cuboid("#FFFFFF", [0.2; 3]), at.to_array());
    actor.components.remove("Body");
    actor.components.set_visible(false);
    site(&mut actor, radius);
    actor
}

const VIEWS: [(&str, &str); 3] = [
    ("view ground", "Ground"),
    ("view orbit", "Orbit"),
    ("view outpost", "Far side"),
];

fn tell(name: &str) -> K {
    K::Broadcast { name: name.into() }
}

fn hear(x: i32, name: &str, then: Vec<K>) -> Strand {
    let mut kinds = vec![K::WhenMessage { name: name.into() }];
    kinds.extend(then);
    let mut made = strand(x, kinds);
    made.y = 700;
    made
}

fn prop(element: &str, prop: UiProp, value: Value) -> K {
    K::SetUiProp {
        element: Value::text(element),
        prop,
        value,
    }
}

fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}

/// The row of buttons that time standing still brings up.
const ROW: [(&str, &str, &str); 5] = [
    ("to ground", "Ground", "view ground"),
    ("to orbit", "Orbit", "view orbit"),
    ("to outpost", "Far side", "view outpost"),
    ("skip", "A turn later", "go on"),
    ("go on", "Go on", "go on"),
];

/// Keys, buttons and the readout. None of it touches the scar but `one turn
/// later` and `start over`, which move the clock.
fn keeper() -> Actor {
    let mut keeper = actor_at("Keeper", cuboid("#FFFFFF", [0.2; 3]), [0.0, -3.0, 0.0]);
    keeper.components.remove("Body");
    keeper.components.set_visible(false);

    let mut show = vec![K::WhenStarted];
    show.extend(label("hint", UiAnchor::TopLeft, 16.0, 16.0, 330.0, 124.0));
    show.extend(label(
        "board",
        UiAnchor::TopRight,
        -16.0,
        16.0,
        360.0,
        172.0,
    ));
    show.push(write(
        "hint",
        Value::text(
            "Something warm is on the wall. Go out and look.\n\
             1 ground, 2 orbit, 3 far side\n\
             F stop time, T one turn later\n\
             Z zoom, R start over",
        ),
    ));
    let mut stop = Vec::new();
    for (i, (name, text, _)) in ROW.into_iter().enumerate() {
        stop.extend([
            K::ShowButton {
                element: Value::text(name),
                label: Value::text(text),
                anchor: UiAnchor::Bottom,
                x: num((i as f64 - 2.0) * 150.0),
                y: num(-24.0),
                width: num(142.0),
                height: num(42.0),
                parent: Value::text(""),
            },
            prop(name, UiProp::Background, Value::text("#22304a")),
            prop(name, UiProp::TextColor, Value::text("#FFFFFF")),
        ]);
    }
    let hundredths = |value: Value| {
        let times = op(Op::Round, vec![op(Op::Mul, vec![value, num(100.0)])]);
        op(Op::Div, vec![times, num(100.0)])
    };
    let percent = |place: &str| {
        join(vec![
            op(Op::Round, vec![read("glow_shows", &[SCAR, MOON, place])]),
            Value::text("% shows, "),
            hundredths(read("glow_lux_outside", &[SCAR, MOON, place])),
            Value::text(" lux\n"),
        ])
    };
    show.push(forever(vec![
        write(
            "board",
            join(vec![
                Value::text("Clock "),
                op(Op::Round, vec![read("glow_clock", &[])]),
                Value::text(" s, scar at "),
                op(Op::Round, vec![read("glow_heat", &[SCAR, MOON])]),
                Value::text("% heat\nWorkshop: "),
                percent(WORKSHOP),
                Value::text("Orbit: "),
                percent(ORBIT),
                Value::text("Far side: "),
                percent(OUTPOST),
                Value::text("On you: "),
                hundredths(read("glow_lux", &[SCAR, MOON, "Player"])),
                Value::text(" lux, hidden by "),
                read("glow_hidden", &[SCAR, MOON, "Player"]),
            ]),
        ),
        wait(0.1),
    ]));
    let mut strands = vec![strand(0, show)];

    for (i, (view, _)) in VIEWS.into_iter().enumerate() {
        let x = 420 + 260 * i as i32;
        strands.push(key(x, &(i + 1).to_string(), vec![tell(view)]));
    }
    // The buttons are up before the world stands still.
    stop.extend([
        K::SetMouseLocked { locked: false },
        wait(0.05),
        K::PauseGame,
    ]);
    strands.push(key(1200, "f", stop));
    strands.push(key(1460, "t", vec![tell("one turn later")]));
    strands.push(key(
        1720,
        "r",
        vec![act("set_glow_clock", vec![num(0.0)]), tell("view ground")],
    ));
    for (i, (name, _, message)) in ROW.into_iter().enumerate() {
        let mut kinds = vec![
            K::WhenUiClicked {
                element: name.into(),
            },
            tell(message),
        ];
        if name == "skip" {
            // The world has to go on for its clock to move.
            kinds.push(tell("one turn later"));
        }
        let mut click = strand(420 + 260 * i as i32, kinds);
        click.y = 420;
        strands.push(click);
    }
    strands.push(hear(
        0,
        "one turn later",
        vec![act(
            "set_glow_clock",
            vec![op(
                Op::Add,
                vec![read("glow_clock", &[]), num(f64::from(TURN))],
            )],
        )],
    ));
    let mut go: Vec<K> = (ROW.iter())
        .map(|(name, ..)| K::HideElement {
            element: Value::text(*name),
        })
        .collect();
    go.extend([K::SetMouseLocked { locked: true }, K::ResumeGame]);
    strands.push(hear(420, "go on", go));
    strands.push(playtest());
    scripts(&mut keeper, strands);
    keeper
}

/// Plays the night through on the clock alone.
fn playtest() -> Strand {
    let expect =
        |condition: Value, message: &str| act("expect", vec![condition, Value::text(message)]);
    let shows = |place: &str| read("glow_shows", &[SCAR, MOON, place]);
    let over = |a: Value, b: f64| op(Op::Gt, vec![a, num(b)]);
    let under = |a: Value, b: f64| op(Op::Gt, vec![num(b), a]);
    let at = |seconds: f32| {
        vec![
            act("set_glow_clock", vec![num(f64::from(seconds))]),
            wait(0.1),
        ]
    };
    let mut kinds = vec![
        K::WhenTestRuns {
            name: "The scar sets, and comes round cooler".into(),
        },
        wait(0.1),
    ];
    kinds.extend(at(0.0));
    kinds.extend([
        expect(
            over(shows(WORKSHOP), 90.0),
            "The workshop should face the scar at the start",
        ),
        expect(
            under(shows(OUTPOST), 0.001),
            "The far side sees a scar that is on the other side of the moon",
        ),
        expect(
            op(
                Op::Eq,
                vec![
                    read("glow_hidden", &[SCAR, MOON, "Player"]),
                    Value::text("a wall"),
                ],
            ),
            "The workshop's walls should keep the scar off the player",
        ),
        set("first heat", read("glow_heat", &[SCAR, MOON])),
    ]);
    kinds.extend(at(TURN * 0.25));
    kinds.extend([
        expect(
            under(shows(WORKSHOP), 0.001),
            "The scar still lights the workshop from behind the moon",
        ),
        expect(
            over(shows(ORBIT), 50.0),
            "The orbit camera lost sight of the scar",
        ),
    ]);
    kinds.extend(at(TURN));
    kinds.extend([
        expect(
            over(shows(WORKSHOP), 90.0),
            "The scar didn't come round again",
        ),
        expect(
            under(read("glow_heat", &[SCAR, MOON]), 100.0),
            "The scar never cooled",
        ),
        expect(
            op(
                Op::Gt,
                vec![
                    op(Op::Mul, vec![var("first heat"), num(0.55)]),
                    read("glow_heat", &[SCAR, MOON]),
                ],
            ),
            "One turn should halve the scar's heat",
        ),
    ]);
    kinds.extend(at(0.0));
    kinds.push(act("pass_test", vec![]));
    let mut test = strand(840, kinds);
    test.y = 980;
    test
}

/// What the player's own view does.
fn player(scene: &mut Scene) {
    let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") else {
        return;
    };
    let fov = |fov: f64| K::SetCameraFov { fov: num(fov) };
    player.graph.strands.extend(
        [
            hear(
                0,
                "view ground",
                vec![
                    K::AttachComponent {
                        component: "Camera".into(),
                    },
                    K::SetCameraView {
                        view: CameraView::FirstPerson,
                    },
                    fov(75.0),
                    set("zoomed", num(0.0)),
                ],
            ),
            key(
                0,
                "z",
                vec![K::IfElse {
                    condition: op(Op::Eq, vec![var("zoomed"), num(0.0)]),
                    then_body: body(vec![fov(30.0), set("zoomed", num(1.0))]),
                    else_body: body(vec![fov(75.0), set("zoomed", num(0.0))]),
                }],
            ),
        ]
        .map(Arc::new),
    );
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the scar light template is 3D only".into());
    }
    let (mut project, library, id) = start(name, mode, PlayerPreset::FirstPerson3d, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
        if let Some(player) = scene.actors.iter_mut().find(|a| a.name == "Player") {
            let placement = player.components.placement_mut();
            // Inside, with the strip of light ahead.
            (placement.position, placement.rotation) = ([0.6, 0.95, -1.6], [0.0, 180.0, 0.0]);
        }
    })?;
    for (name, value) in [("zoomed", 0.0), ("first heat", 0.0)] {
        project.globals.push(VariableDef {
            name: name.into(),
            value: Evaluated::Number(value),
        });
    }

    let world = &mut project.world;
    world.background = "#020308".into();
    // A far, faint sun, under this hill's horizon: it shapes the moon and
    // leaves the night on the ground alone.
    world.lighting.light_direction = [8.5, -3.5, 4.0];
    world.lighting.light_color = "#DCE8FF".into();
    world.lighting.illuminance = 6.0;
    world.lighting.ambient_color = "#8FA6D8".into();
    world.lighting.ambient_brightness = 0.9;
    world.lighting.shadow_map_size = 4096;
    world.sky.kind = SkyKind::Gradient;
    world.sky.lighting = false;
    world.sky.reflections = false;
    world.sky.gradient.top = "#020308".into();
    world.sky.gradient.middle = "#03050B".into();
    world.sky.gradient.bottom = "#010204".into();
    world.sky.gradient.warmth = 0.0;
    world.sky.gradient.brightness = 1.0;
    world.sky.stars.enabled = true;
    let stars = &mut world.sky.stars;
    (stars.density, stars.brightness, stars.magnitude_slope) = (0.02, 1.5, 6.0);
    stars.horizon_fade = 2.0;
    // Fixed exposure: whatever gets darker or brighter here really does.
    world.post.exposure_ev = 3.0;
    world.post.tonemapping = TonemapName::ReinhardLuminance;
    world.post.bloom_enabled = true;
    world.post.bloom_intensity = 0.015;

    let library = &library;
    let scene = project.active_scene_mut();
    if let Some(ActorComponent::Camera { camera }) =
        (scene.actor_mut(&id)).and_then(|player| player.components.get_mut("Camera"))
    {
        camera.fov = 75.0;
    }
    player(scene);
    scene.add_actor(moon());
    hill(scene, library)?;
    workshop(scene, library)?;
    scene.add_actor(middle(WORKSHOP, Vec3::new(0.0, 1.5, 0.0), 40.0));
    let far = outpost(scene, library)?;
    scene.add_actor(middle(OUTPOST, far + Vec3::new(0.0, 1.0, -2.0), 20.0));

    // Above the side the scar sets on, where the workshop has lost it.
    let moon_at = towards_moon() * AWAY;
    let lean = Quat::from_euler(EulerRot::XYZ, UP.to_radians(), 0.0, 0.0);
    let orbit = moon_at + lean * Vec3::new(0.866, -0.3, -0.5).normalize() * 230.0;
    scene.add_actor(camera(ORBIT, orbit, moon_at, 45.0, "view orbit"));
    let eye = far + Vec3::new(0.2, 2.2, -4.2);
    let look = far + Vec3::new(0.5, 1.2, 0.0);
    scene.add_actor(camera("Far side camera", eye, look, 60.0, "view outpost"));
    scene.add_actor(keeper());
    Ok(finish(project, library.clone()))
}
