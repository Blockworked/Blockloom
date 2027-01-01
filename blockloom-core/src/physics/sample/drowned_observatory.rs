//! The Drowned Observatory: three galleries that run through each other, open
//! shafts between them, and an instrument hung in the water in the middle.
//!
//! Each gallery is a square ring in a plane of its own, and every two of them
//! cross in two chambers. Nothing turns the instrument but the way it is
//! swum: round a ring it comes back turned about that ring's middle line, and
//! after two rings it matters which came first. The receivers want turns that
//! nobody can give it straight. Nothing here looks at where the swimmer has
//! been. A receiver only looks at how the instrument sits in it.
//!
//! One plan is built three times: in hyperbolic, spherical and flat space.
//! In flat space no way turns anything, so there every receiver is easy.

use super::super::MaterialLibrary;
use super::super::genres::{actor_at, body, cuboid, finish, global, num, op, start, strand, var};
use super::super::presets::PlayerPreset;
use super::living::{act, join, read};
pub(super) use super::living::{key, label, write};
use super::surfaces::{PLATES, TILES, dressed};
use super::ways::{forever, scripts, wait, when};
use crate::blocks::{InstructionKind as K, Strand};
use crate::components::{ActorComponent, LightSpec};
use crate::curved::free::{MoverSpec, Moves, PropSpec};
use crate::curved::kernel::volume::{Pose, V3, Volume};
use crate::curved::rooms::{Room, Wall, hall};
use crate::curved::setup::Finish;
use crate::curved::space::place_for;
use crate::curved::{Curve, Fills, Geometry};
use crate::physics::ColliderSpec;
use crate::project::{Actor, Project, Scene};
use crate::scene::{Mode, Placement};
use crate::ui::UiAnchor;
use crate::value::{Evaluated, Op, Value};

/// What is carried.
pub const INSTRUMENT: &str = "Instrument";
/// The scenes, in the order N goes through them.
pub const SCENES: [&str; 3] = [
    "Hyperbolic Observatory",
    "Spherical Observatory",
    "Flat Observatory",
];

/// From the middle to the middle of each crossing chamber, metres.
pub const OUT: f64 = 7.2;
/// Inside of a chamber and of a gallery.
const CHAMBER: f64 = 4.0;
const GALLERY: f64 = 2.7;
const THICK: f64 = 0.25;
/// How near its middle, and how near its turn, a receiver wants it.
pub const NEAR: f64 = 0.9;
pub const CLOSE: f64 = 8.0;

/// A stop on a way: 1, 0 or -1 along each axis. One of them is a chamber, two
/// are the corner between two chambers, none is the middle.
pub type Stop = [i8; 3];

/// Somewhere the instrument can be put, and the way that would bring it there
/// turned as it wants. Any other way with the same end does as well.
pub struct Receiver {
    pub name: &'static str,
    color: &'static str,
    pub chamber: Stop,
    pub way: &'static [Stop],
}

/// Half round the gallery that stands across, then half round the one that
/// runs fore and aft.
const ACROSS_THEN_ALONG: &[Stop] = &[
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [-1, 1, 0],
    [-1, 0, 0],
    [0, 0, 0],
    [0, 1, 0],
    [0, 1, 1],
    [0, 0, 1],
    [0, -1, 1],
    [0, -1, 0],
    [0, 0, 0],
];
/// The same two the other way about.
const ALONG_THEN_ACROSS: &[Stop] = &[
    [0, 1, 0],
    [0, 1, 1],
    [0, 0, 1],
    [0, -1, 1],
    [0, -1, 0],
    [0, 0, 0],
    [1, 0, 0],
    [1, 1, 0],
    [0, 1, 0],
    [-1, 1, 0],
    [-1, 0, 0],
    [0, 0, 0],
];

pub const RECEIVERS: [Receiver; 3] = [
    Receiver {
        name: "Pearl",
        color: "#F4EBD9",
        chamber: [1, 0, 0],
        way: &[],
    },
    Receiver {
        name: "Amber",
        color: "#FFB238",
        chamber: [0, 0, -1],
        way: ACROSS_THEN_ALONG,
    },
    Receiver {
        name: "Jade",
        color: "#4FD1A5",
        chamber: [0, -1, 0],
        way: ALONG_THEN_ACROSS,
    },
];

/// The rings, by the axis each goes round, with the color of its walls.
const RINGS: [(&str, &str); 3] = [
    ("Coral gallery", "#D98272"),
    ("Brass gallery", "#C9A45C"),
    ("Teal gallery", "#5FA8A6"),
];

const AXES: [(&str, usize, i8); 6] = [
    ("East", 0, 1),
    ("West", 0, -1),
    ("Upper", 1, 1),
    ("Lower", 1, -1),
    ("South", 2, 1),
    ("North", 2, -1),
];

pub fn geometry(curve: Curve) -> Geometry {
    Geometry {
        curve,
        fills: Fills::Space,
        radius: 12.0,
        edge: 26.0,
        sight: 48.0,
        remembers: true,
    }
}

fn toward(axis: usize, by: f64) -> V3 {
    let mut v = [0.0; 3];
    v[axis] = by;
    v
}

/// Where a stop is. Galleries leave their chambers square, so how far off
/// their corners are is up to the space.
pub fn stop(space: &Volume, at: Stop) -> Pose {
    let axes: Vec<usize> = (0..3).filter(|i| at[*i] != 0).collect();
    match axes[..] {
        [] => Pose::MIDDLE,
        [one] => space.go(toward(one, f64::from(at[one]) * OUT)),
        [one, two, ..] => {
            let chamber = space.go(toward(one, f64::from(at[one]) * OUT));
            space.travel(&chamber, toward(two, f64::from(at[two]) * corner(space)))
        }
    }
}

/// From a chamber to the corner of a gallery.
fn corner(space: &Volume) -> f64 {
    let r = space.radius();
    let t = space.tn(OUT / r);
    if space.sign() < 0.0 {
        (t * (OUT / r).cosh()).atanh() * r
    } else if space.sign() > 0.0 {
        (t * (OUT / r).cos()).atan() * r
    } else {
        OUT
    }
}

/// How something that started level in the middle comes to lie after it was
/// carried straight from stop to stop and then to `end`.
pub fn carried(space: &Volume, way: &[Stop], end: &Pose) -> Pose {
    let mut at = Pose::MIDDLE;
    let stops = way.iter().map(|s| stop(space, *s).at());
    for to in stops.chain(std::iter::once(end.at())) {
        let log = space.way(&at, to);
        at = space.travel(&at, log.along);
    }
    at
}

fn stand(space: &Volume, pose: &Pose, mut actor: Actor) -> Actor {
    actor.components.remove("Body");
    *actor.components.placement_mut() = place_for(space, pose, &Placement::default());
    actor
}

fn bare(name: &str, color: &str, size: V3) -> Actor {
    actor_at(name, cuboid(color, size.map(|v| v as f32)), [0.0; 3])
}

/// Something solid that stays.
fn solid(
    scene: &mut Scene,
    library: &MaterialLibrary,
    pose: &Pose,
    actor: Actor,
) -> Result<String, String> {
    let space = scene.world.geometry.volume();
    let id = scene.add_actor(stand(&space, pose, actor));
    scene.add_collider(&id, ColliderSpec::from_look(), library)?;
    Ok(id)
}

fn galleries(scene: &mut Scene, library: &MaterialLibrary) -> Result<(), String> {
    let space = scene.world.geometry.volume();
    let way_in = Wall::Opening {
        size: [GALLERY - 0.2; 2],
        at: [0.0; 2],
    };
    for (name, axis, sign) in AXES {
        let at = stop(&space, {
            let mut s = [0; 3];
            s[axis] = sign;
            s
        });
        let outer = axis * 2 + usize::from(sign < 0);
        let inner = axis * 2 + usize::from(sign > 0);
        let mut room = Room::new(at, [CHAMBER; 3], THICK);
        for wall in &mut room.walls {
            *wall = way_in;
        }
        // Open to the middle, and closed to the sea but for a round of light.
        room.walls[inner] = Wall::Gone;
        room.walls[outer] = if axis == 1 && sign < 0 {
            Wall::Closed
        } else {
            Wall::Opening {
                size: [1.5; 2],
                at: [0.0; 2],
            }
        };
        let finish = Finish {
            color: "#D8D2C4".into(),
            material: Some(dressed(TILES, 0.55, 0.0)),
            lamp: 0.0,
        };
        scene.add_room(&format!("{name} chamber"), &room, &finish, library)?;
    }
    // A wall on the outside of a corner goes on until it meets the next.
    let angle = {
        let (at, one, two) = (
            stop(&space, [1, 1, 0]),
            stop(&space, [1, 0, 0]),
            stop(&space, [0, 1, 0]),
        );
        let (a, b) = (space.way(&at, one.at()), space.way(&at, two.at()));
        let dot: f64 = (0..3).map(|i| a.along[i] * b.along[i]).sum();
        (dot / (a.distance * b.distance)).clamp(-1.0, 1.0).acos()
    };
    let past = (GALLERY * 0.5 + THICK) / (angle * 0.5).tan();
    for (ring, (name, color)) in RINGS.into_iter().enumerate() {
        let (one, two) = ((ring + 1) % 3, (ring + 2) % 3);
        for (i, (from, to)) in [(one, two), (two, one)].into_iter().enumerate() {
            for (a, b) in [(1i8, 1i8), (1, -1), (-1, 1), (-1, -1)] {
                let mut start = [0i8; 3];
                start[from] = a;
                let from_at = stop(&space, start);
                // Walls of the two halves of a corner would lie in one face.
                let wide = GALLERY + 0.02 * i as f64;
                let mut run = hall(
                    &space,
                    &from_at,
                    // Not through `stop`, which knows a corner from one side.
                    space
                        .travel(&from_at, toward(to, f64::from(b) * corner(&space)))
                        .at(),
                    toward(from, a.into()),
                    [wide, GALLERY],
                    [CHAMBER * 0.5 + THICK, -past],
                    THICK,
                )?;
                // Open to the middle the whole way, so nobody has to follow it.
                run.walls[3] = Wall::Gone;
                let finish = Finish {
                    color: color.into(),
                    material: Some(dressed(PLATES, 0.45, 0.35)),
                    lamp: 0.0,
                };
                scene.add_room(name, &run, &finish, library)?;
            }
        }
    }
    Ok(())
}

/// How high the cradle hangs.
const LOW: f64 = -0.8;

/// The three pointers that show how something is turned: a long one ahead, a
/// mast up and a short arm right.
fn pointers(scale: f64) -> [(&'static str, &'static str, V3, V3); 3] {
    let t = 0.11 * scale;
    [
        (
            "barrel",
            "#E4572E",
            [0.0, 0.0, -0.45 * scale],
            [t, t, 0.8 * scale],
        ),
        (
            "mast",
            "#2E86E4",
            [0.0, 0.36 * scale, 0.0],
            [t, 0.62 * scale, t],
        ),
        (
            "arm",
            "#F2C14E",
            [0.27 * scale, 0.0, 0.0],
            [0.42 * scale, t, t],
        ),
    ]
}

fn instrument(scene: &mut Scene, library: &MaterialLibrary) -> Result<(), String> {
    let space = scene.world.geometry.volume();
    let mut core = bare(INSTRUMENT, "#DDE6EE", [0.34; 3]);
    core.components.insert(ActorComponent::SpaceProp {
        prop: PropSpec {
            reach: 3.2,
            hold: 1.7,
            mass: 12.0,
            drag: 1.5,
            spin_drag: 3.0,
            ..PropSpec::default()
        },
    });
    let id = solid(scene, library, &Pose::MIDDLE, core)?;
    for (name, color, at, size) in pointers(1.0) {
        let part = bare(&format!("Instrument {name}"), color, size);
        let child = scene.add_actor(stand(&space, &space.go(at), part));
        scene.move_actor(&child, &id, "")?;
    }
    // The cradle it hangs in, and the cables that hold that.
    for (i, axis) in [0usize, 2].into_iter().enumerate() {
        for side in [-1.0, 1.0] {
            let other = 2 - axis;
            let mut size = [0.05; 3];
            size[other] = 2.2 + 0.1 * i as f64;
            // Under the instrument, clear of whoever comes to take it.
            let mut at = toward(axis, 1.1 * side);
            at[1] = LOW;
            let at = space.go(at);
            solid(scene, library, &at, bare("Cradle bar", "#8C7A55", size))?;
            let top = OUT - CHAMBER * 0.5;
            let from = space.go([1.1 * side, LOW, if i == 0 { 1.1 } else { -1.1 }]);
            let (rope, far) = crate::curved::rooms::between(
                &space,
                &from,
                space
                    .travel(
                        &stop(&space, [0, 1, 0]),
                        [1.6 * side, -CHAMBER * 0.5, if i == 0 { 1.6 } else { -1.6 }],
                    )
                    .at(),
                [0.0, 0.0, 1.0],
            )
            .ok_or("a cable has no length")?;
            debug_assert!(far < top * 2.0);
            solid(
                scene,
                library,
                &rope,
                bare("Cable", "#3E4A4F", [0.03, 0.03, far]),
            )?;
        }
    }
    let cradle = bare("Cradle", "#FFFFFF", [0.05; 3]);
    let mut cradle = stand(&space, &Pose::MIDDLE, cradle);
    cradle.components.remove("Look");
    scene.add_actor(cradle);
    Ok(())
}

fn light(scene: &mut Scene, name: &str, at: &Pose, color: &str, lumens: f32, range: f32) -> String {
    let space = scene.world.geometry.volume();
    let mut lamp = stand(&space, at, bare(name, color, [0.1; 3]));
    lamp.components.remove("Look");
    lamp.components.insert(ActorComponent::Light {
        light: LightSpec {
            color: color.into(),
            intensity: lumens,
            range,
            shadows: true,
            ..LightSpec::default()
        },
    });
    scene.add_actor(lamp)
}

pub(super) fn text(parts: Vec<Value>) -> Value {
    (parts.into_iter())
        .reduce(|a, b| join(vec![a, b]))
        .unwrap_or_else(|| Value::text(""))
}

fn whole(value: Value) -> Value {
    op(Op::from_name("Round"), vec![value])
}

pub(super) fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.to_string(),
        value,
    }
}

pub(super) fn is(name: &str, value: Value) -> Value {
    op(Op::Eq, vec![var(name), value])
}

pub(super) fn either(condition: Value, then: Vec<K>, otherwise: Vec<K>) -> K {
    K::IfElse {
        condition,
        then_body: body(then),
        else_body: body(otherwise),
    }
}

fn receivers(scene: &mut Scene) {
    let space = scene.world.geometry.volume();
    for receiver in &RECEIVERS {
        let pose = carried(&space, receiver.way, &stop(&space, receiver.chamber));
        let name = format!("{} receiver", receiver.name);
        let lit = receiver.name.to_lowercase();
        let said = format!("{lit} says");
        // The middle of it is a small pale block that shows when it is filled.
        let mut heart = bare(&name, "#26343B", [0.16; 3]);
        let sits = op(
            Op::And,
            vec![
                op(
                    Op::Lt,
                    vec![read("space_distance", &[INSTRUMENT]), num(NEAR)],
                ),
                op(
                    Op::Lt,
                    vec![read("space_turned", &[INSTRUMENT, &name]), num(CLOSE)],
                ),
            ],
        );
        let tell = text(vec![
            Value::text(format!("{}: ", receiver.name)),
            whole(read("space_turned", &[INSTRUMENT, &name])),
            Value::text(" degrees off"),
        ]);
        scripts(
            &mut heart,
            vec![
                strand(
                    0,
                    vec![
                        K::WhenSceneStarts,
                        set(&lit, num(0.0)),
                        forever(vec![
                            either(
                                sits,
                                vec![when(
                                    is(&lit, num(0.0)),
                                    vec![
                                        set(&lit, num(1.0)),
                                        K::SetColor {
                                            color: Value::text(receiver.color),
                                        },
                                        K::Broadcast {
                                            name: "aligned".into(),
                                        },
                                    ],
                                )],
                                vec![],
                            ),
                            either(
                                op(
                                    Op::Lt,
                                    vec![read("space_distance", &[INSTRUMENT]), num(2.6)],
                                ),
                                vec![set(&said, tell)],
                                vec![set(&said, Value::text(""))],
                            ),
                            wait(0.05),
                        ]),
                    ],
                ),
                strand(
                    600,
                    vec![
                        K::WhenMessage {
                            name: "start over".into(),
                        },
                        set(&lit, num(0.0)),
                        K::SetColor {
                            color: Value::text("#26343B"),
                        },
                    ],
                ),
            ],
        );
        scene.add_actor(stand(&space, &pose, heart));
        // How it wants the instrument, in the instrument's own colors: a mark
        // off the end of each pointer.
        for (part, color, at, size) in pointers(1.0) {
            let tip: V3 = std::array::from_fn(|i| {
                at[i].signum()
                    * f64::from(u8::from(at[i] != 0.0))
                    * (at[i].abs() + size[i] * 0.5 + 0.12)
            });
            let mark = bare(&format!("{} {part} mark", receiver.name), color, {
                std::array::from_fn(|i| if at[i] == 0.0 { 0.3 } else { 0.05 })
            });
            scene.add_actor(stand(&space, &space.travel(&pose, tip), mark));
        }
        light(
            scene,
            &format!("{} glow", receiver.name),
            &space.travel(&pose, [0.0, 0.0, 0.0]),
            receiver.color,
            24_000.0,
            5.0,
        );
    }
}

const KEYS: &str = "WASD swim, mouse look, Space up, C down, Z X roll, Shift fast\nE take or let go, F throw, H measure, R start over, N next space";

fn swimmer(next: &str, story: &str) -> Vec<Strand> {
    let held = || read("space_held", &[]);
    let full = || op(Op::Neq, vec![held(), Value::text("")]);
    let mut hud = vec![K::WhenSceneStarts];
    hud.extend(label("story", UiAnchor::TopLeft, 16.0, 16.0, 480.0, 146.0));
    hud.push(write("story", Value::text(story)));
    hud.extend(label(
        "lights",
        UiAnchor::TopRight,
        -16.0,
        16.0,
        260.0,
        92.0,
    ));
    hud.extend(label("news", UiAnchor::Bottom, 0.0, -86.0, 760.0, 42.0));
    hud.push(write(
        "news",
        Value::text("The instrument hangs ahead. Look at it up close and press E."),
    ));
    hud.extend(label("keys", UiAnchor::Bottom, 0.0, -16.0, 760.0, 62.0));
    hud.push(write("keys", Value::text(KEYS)));
    let count = (RECEIVERS.iter())
        .map(|r| var(&r.name.to_lowercase()))
        .reduce(|a, b| op(Op::Add, vec![a, b]))
        .unwrap_or_else(|| num(0.0));
    let near = text(
        RECEIVERS
            .iter()
            .map(|r| var(&format!("{} says", r.name.to_lowercase())))
            .collect(),
    );
    hud.push(forever(vec![
        write(
            "lights",
            text(vec![
                Value::text("Receivers lit: "),
                count,
                Value::text(" of 3\nCarried "),
                whole(read("space_carried", &[INSTRUMENT])),
                Value::text(" m\n"),
                near,
            ]),
        ),
        wait(0.1),
    ]));
    let take = either(
        full(),
        vec![
            act("space_drop", vec![]),
            write(
                "news",
                Value::text("It floats where you left it, turned as it was."),
            ),
        ],
        vec![
            act("space_grab", vec![]),
            wait(0.1),
            either(
                full(),
                vec![write(
                    "news",
                    Value::text(
                        "It keeps its direction while you turn. Only the way you swim can turn it.",
                    ),
                )],
                vec![write(
                    "news",
                    Value::text("Nothing in reach. Swim nearer and look at it."),
                )],
            ),
        ],
    );
    let measure = vec![write(
        "news",
        text(vec![
            Value::text("Brought straight back, it would be turned "),
            whole(read("space_turned", &[INSTRUMENT, "Cradle"])),
            Value::text(" degrees against how it hung."),
        ]),
    )];
    let over = vec![
        act("space_start_over", vec![]),
        K::Broadcast {
            name: "start over".into(),
        },
        write("news", Value::text("Everything is back where it was.")),
    ];
    let all = (RECEIVERS.iter())
        .map(|r| is(&r.name.to_lowercase(), num(1.0)))
        .reduce(|a, b| op(Op::And, vec![a, b]))
        .unwrap_or_else(|| num(1.0));
    vec![
        strand(0, hud),
        key(0, "e", vec![take]),
        key(0, "f", vec![act("space_throw", vec![num(5.0)])]),
        key(0, "h", measure),
        key(0, "r", over),
        key(
            0,
            "n",
            vec![K::SwitchScene {
                scene: Value::text(next),
                transition: Value::text("fade"),
            }],
        ),
        strand(
            0,
            vec![
                K::WhenMessage {
                    name: "aligned".into(),
                },
                wait(0.05),
                either(
                    all,
                    vec![write(
                        "news",
                        Value::text("All three receivers are lit. The observatory sees again."),
                    )],
                    vec![write(
                        "news",
                        Value::text("A receiver lights up. It sits just right."),
                    )],
                ),
            ],
        ),
    ]
}

const STORIES: [&str; 3] = [
    "Drowned Observatory, hyperbolic\nBring the instrument to each receiver, lined up with its marks.\nHands can't turn it. Swimming it round a gallery does, and it matters which one comes first.",
    "Drowned Observatory, spherical\nThe same plan on a sphere. Here a gallery turns the instrument the other way, and less.\nLook far enough and you see round the far side.",
    "Drowned Observatory, flat\nThe same plan in flat space. Swim any way you like: does the instrument ever turn?",
];

/// Everything in one of the scenes.
fn fill(
    scene: &mut Scene,
    library: &MaterialLibrary,
    next: &str,
    story: &str,
) -> Result<(), String> {
    let space = scene.world.geometry.volume();
    let world = &mut scene.world;
    world.background = "#0B2A33".into();
    world.fog.height.enabled = true;
    (world.fog.height.distance, world.fog.height.falloff) = (60.0, 0.0);
    for color in [
        &mut world.fog.height.day_color,
        &mut world.fog.height.dusk_color,
        &mut world.fog.height.night_color,
    ] {
        *color = "#0B2A33".into();
    }
    world.lighting.ambient_color = "#9CC9D6".into();
    world.lighting.ambient_brightness = 420.0;
    world.lighting.illuminance = 0.0;
    galleries(scene, library)?;
    instrument(scene, library)?;
    receivers(scene);
    for (name, axis, sign) in AXES {
        let chamber = space.go(toward(axis, f64::from(sign) * (OUT + 1.1)));
        light(
            scene,
            &format!("{name} lamp"),
            &chamber,
            "#FFE2B8",
            170_000.0,
            14.0,
        );
    }
    light(
        scene,
        "Middle lamp",
        &space.go([0.0, 2.6, 0.0]),
        "#BFE9FF",
        190_000.0,
        13.0,
    );
    let player = (scene.actors.iter_mut())
        .find(|a| a.components.space_mover().is_some())
        .ok_or("the swimmer went missing")?;
    scripts(player, swimmer(next, story));
    *player.components.placement_mut() =
        place_for(&space, &stop(&space, [0, 0, 1]), &Placement::default());
    if let Some(ActorComponent::SpaceMover { mover }) = player.components.get_mut("SpaceMover") {
        *mover = MoverSpec {
            speed: 3.2,
            sprint: 7.0,
            grip: 3.0,
            ..MoverSpec::default()
        };
    }
    Ok(())
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the drowned observatory template is 3D only".into());
    }
    let (mut project, _, _) = start(name, mode, PlayerPreset::FirstPerson3d, |scene| {
        scene.actors.retain(|a| a.name == "Player");
    })?;
    for receiver in &RECEIVERS {
        global(&mut project, &receiver.name.to_lowercase(), 0.0);
        global(
            &mut project,
            &format!("{} says", receiver.name.to_lowercase()),
            0.0,
        );
        if let Some(made) = project.globals.last_mut() {
            made.value = Evaluated::Text(String::new());
        }
    }
    let first = project.active_scene().id.clone();
    let mut ids = vec![first.clone()];
    for _ in 1..SCENES.len() {
        ids.push(project.duplicate_scene(&first)?);
    }
    let curves = [Curve::Hyperbolic, Curve::Spherical, Curve::Flat];
    for (i, id) in ids.iter().enumerate() {
        project.rename_scene(id, SCENES[i])?;
        project.open_space(id, geometry(curves[i]), Moves::Fly)?;
        let library = project.physics.materials.clone();
        let scene = project.scene_mut(id).ok_or("a scene went missing")?;
        fill(scene, &library, SCENES[(i + 1) % SCENES.len()], STORIES[i])?;
    }
    project.set_active_scene(&first)?;
    project.set_default_scene(&first)?;
    let library = project.physics.materials.clone();
    Ok(finish(project, library))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curved::kernel::volume::angle;

    fn made() -> Project {
        build("Drowned Observatory", Mode::ThreeD).unwrap()
    }

    #[test]
    fn every_scene_stands_in_its_space() {
        let project = made();
        let found = crate::curved::check::problems(&project);
        let said: Vec<_> = found
            .iter()
            .map(|p| format!("{}: {}", p.scene, p.message))
            .collect();
        assert!(said.is_empty(), "{said:#?}");
        let counts: Vec<_> = project.scenes.iter().map(|s| s.actors.len()).collect();
        println!("{counts:?}");
        assert!(counts.iter().all(|n| *n == counts[0]), "{counts:?}");
    }

    #[test]
    fn what_the_receivers_want_depends_on_the_space_and_on_the_order() {
        for curve in [Curve::Hyperbolic, Curve::Spherical, Curve::Flat] {
            let space = geometry(curve).volume();
            let end = stop(&space, [0, 0, -1]);
            let wants = |way| carried(&space, way, &end);
            let between =
                |a: &Pose, b: &Pose| angle(space.turn_between(a, b).unwrap()).to_degrees();
            let straight = wants(&[]);
            let (one, two) = (wants(ACROSS_THEN_ALONG), wants(ALONG_THEN_ACROSS));
            let (turned, apart) = (between(&one, &straight), between(&one, &two));
            println!("{curve:?}: turned {turned:.1}, orders {apart:.1}");
            if curve == Curve::Flat {
                assert!(turned < 1e-6 && apart < 1e-6);
            } else {
                assert!(turned > 4.0 * CLOSE, "{curve:?}: {turned}");
                assert!(apart > 2.0 * CLOSE, "{curve:?}: {apart}");
            }
        }
    }
}
