//! The Long Orchard: a garden on curved ground, and a beam on a free pivot.
//!
//! The beam keeps its direction wherever it is carried, and on this ground
//! that is not enough to bring it home pointing where it did: the way round
//! turns it. Laid on the mound in the clearing it is the bridge to whichever
//! ledge it points at. Two walks are written down, each for one ledge. The
//! gold ledge has none, so the player has to work out a way of their own.
//!
//! The same garden is there four times: on saddle ground, on flat ground
//! where no way turns the beam, on a ball, and once in the ordinary engine
//! with the turn of every way between landmarks typed into its blocks.

use super::super::genres::{actor_at, body, cuboid, finish, num, op, place, strand, var};
use super::super::{MaterialLibrary, spec::BodyType};
use super::living::{act, join, key, label, read, write};
use super::ways::{begin, forever, scripts, solid, wait, when};
use crate::blocks::{InstructionKind as K, Strand};
use crate::components::ActorComponent;
use crate::curved::{Curve, Fills, Geometry, NeedleSpec, route};
use crate::project::{Project, Scene};
use crate::scene::{Axis, Mode, Visual};
use crate::ui::UiAnchor;
use crate::value::{Evaluated, Op, Value};

/// What is carried round.
pub const BEAM: &str = "Beam";
/// The scenes, in the order N goes through them.
pub const SCENES: [&str; 4] = [
    "Long Orchard",
    "Flat Orchard",
    "Round Orchard",
    "Typed Orchard",
];
/// How high the mound and every ledge are: too high to step, and nobody
/// jumps here.
const HIGH: f32 = 1.2;
/// Where the middle of a ledge is from the middle of the mound.
const OUT: f64 = 7.0;
/// How far over its feet the keeper carries the beam.
const OVERHEAD: f32 = 3.2;
/// The beam's size.
const SIZE: [f32; 3] = [1.0, 0.25, 13.0];

/// A ledge, and the walk that brings the beam home pointing at it.
struct Ledge {
    name: &'static str,
    color: &'static str,
    walk: &'static [&'static str],
}

const LEDGES: [Ledge; 4] = [
    Ledge {
        name: "White",
        color: "#E9E4D8",
        walk: &[],
    },
    Ledge {
        name: "Red",
        color: "#D1495B",
        walk: &["Well", "Gate"],
    },
    Ledge {
        name: "Blue",
        color: "#3A7CA5",
        walk: &["Well", "Gate", "Hives", "Oak"],
    },
    Ledge {
        name: "Gold",
        color: "#EDAE49",
        walk: &["Well", "Gate", "Hives"],
    },
];

const LANDMARKS: [(&str, [f64; 2]); 4] = [
    ("Well", [-13.0, -10.0]),
    ("Gate", [-16.0, 5.0]),
    ("Hives", [-7.0, 16.0]),
    ("Oak", [9.0, 15.0]),
];

/// One of the four gardens.
struct Garden {
    /// The ground the ledges are placed by, which for the flat and the typed
    /// garden is not the ground it stands on.
    by: Geometry,
    /// How much smaller than the saddle's everything off the clearing is.
    scale: f64,
    tree: &'static str,
    grass: &'static str,
    sky: &'static str,
}

fn saddle() -> Geometry {
    Geometry {
        curve: Curve::Hyperbolic,
        fills: Fills::Ground,
        radius: 12.0,
        edge: 24.0,
        sight: 60.0,
        remembers: true,
    }
}

fn ball() -> Geometry {
    Geometry {
        curve: Curve::Spherical,
        fills: Fills::Ground,
        radius: 9.0,
        edge: 13.0,
        // Past the far side of the ball and most of the way round.
        sight: 50.0,
        remembers: true,
    }
}

impl Garden {
    fn at(&self, name: &str) -> [f64; 2] {
        let spot = LANDMARKS.iter().find(|(n, _)| *n == name);
        spot.map_or([0.0; 2], |(_, at)| at.map(|v| tenth(v * self.scale)))
    }

    /// Which side of the mound the steps are on: the one no written walk
    /// points the beam at.
    fn side(&self) -> f32 {
        if self.by.curve == Curve::Spherical {
            1.0
        } else {
            -1.0
        }
    }

    /// A walk from the clearing past `names`, and back up the steps.
    fn walk(&self, names: &[&str]) -> Vec<[f64; 2]> {
        let mut stops = vec![[0.0; 2]];
        stops.extend(names.iter().map(|n| self.at(n)));
        stops.push([f64::from(self.side() * -START[0]), 0.0]);
        stops.push([0.0; 2]);
        stops
    }

    /// Degrees a beam turns on that walk.
    fn turn(&self, names: &[&str]) -> Result<f64, String> {
        if names.is_empty() {
            return Ok(0.0);
        }
        Ok(route::forecast(&self.by, &self.walk(names), 0.0)?.turned)
    }

    /// Trees between the walks, clear of every way that is written down.
    fn trees(&self) -> Result<Vec<[f64; 2]>, String> {
        let space = self.by.space();
        let long = route::forecast(&self.by, &self.walk(LEDGES[2].walk), 0.0)?;
        let short = route::forecast(&self.by, &self.walk(LEDGES[1].walk), 0.0)?;
        let gold = route::forecast(&self.by, &self.walk(LEDGES[3].walk), 0.0)?;
        let ways: Vec<[f64; 2]> = (long.lines.iter())
            .chain(&short.lines)
            .chain(&gold.lines)
            .flatten()
            .copied()
            .collect();
        let mut out: Vec<[f64; 2]> = Vec::new();
        for ring in 0..6 {
            let far = (7.6 + 2.7 * f64::from(ring)) * self.scale;
            let round = 9 + ring * 4;
            for i in 0..round {
                let turn = (f64::from(i) + 0.5 * f64::from(ring % 2)) / f64::from(round);
                let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
                let at = [cos * far, sin * far].map(tenth);
                let near = |q: &[f64; 2], least: f64| {
                    space.distance(space.point(at), space.point(*q)) < least
                };
                let close = ways.iter().any(|q| near(q, 1.9 * self.scale.sqrt()))
                    || out.iter().any(|q| near(q, 4.2 * self.scale))
                    || far > f64::from(self.by.edge) - 2.0
                    || far < OUT + 2.4;
                if !close {
                    out.push(at);
                }
            }
        }
        Ok(out)
    }
}

fn tenth(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}

fn is(name: &str, value: Value) -> Value {
    op(Op::Eq, vec![var(name), value])
}

fn either(condition: Value, then: Vec<K>, otherwise: Vec<K>) -> K {
    K::IfElse {
        condition,
        then_body: body(then),
        else_body: body(otherwise),
    }
}

fn whole(value: Value) -> Value {
    op(Op::Round, vec![value])
}

fn distance(to: &str) -> Value {
    op(Op::from_name("DistanceTo"), vec![Value::text(to)])
}

/// Everything that stands, the same in every garden.
fn stand(
    scene: &mut Scene,
    library: &MaterialLibrary,
    garden: &Garden,
    edge: f32,
) -> Result<(), String> {
    let mut ground = actor_at(
        "Ground",
        Visual::Plane {
            color: garden.grass.into(),
            size: [edge * 2.0; 2],
        },
        [0.0, -0.1, 0.0],
    );
    ground.components.placement_mut().position = [0.0, -0.1, 0.0];
    place(scene, library, ground, None, false)?;
    solid(
        scene,
        library,
        "Mound",
        "#8C9A6B",
        [-1.8, 0.0, -1.8],
        [1.8, HIGH, 1.8],
    )?;
    let side = garden.side();
    for step in 1..5 {
        let high = HIGH - 0.24 * step as f32;
        let middle = side * (1.8 + 0.5 * (step as f32 - 0.5));
        solid(
            scene,
            library,
            &format!("Step {}", 5 - step),
            "#A3AF83",
            [middle - 0.25, 0.0, -1.8],
            [middle + 0.25, high, 1.8],
        )?;
    }
    for ledge in &LEDGES {
        ledges(scene, library, garden, ledge)?;
    }
    for (name, _) in LANDMARKS {
        landmark(scene, library, name, garden.at(name).map(|v| v as f32))?;
    }
    for (i, [x, z]) in garden.trees()?.into_iter().enumerate() {
        let (x, z, n) = (x as f32, z as f32, i + 1);
        let tall = 1.0 + 0.2 * (i % 3) as f32;
        solid(
            scene,
            library,
            &format!("Trunk {n}"),
            "#7A5C43",
            [x - 0.15, 0.0, z - 0.15],
            [x + 0.15, tall, z + 0.15],
        )?;
        solid(
            scene,
            library,
            &format!("Tree {n}"),
            garden.tree,
            [x - 0.75, tall, z - 0.75],
            [x + 0.75, tall + 1.5, z + 0.75],
        )?;
    }
    Ok(())
}

/// A ledge with a pear on it, out along the bearing its walk gives.
fn ledges(
    scene: &mut Scene,
    library: &MaterialLibrary,
    garden: &Garden,
    ledge: &Ledge,
) -> Result<(), String> {
    let degrees = garden.turn(ledge.walk)?;
    let (sin, cos) = degrees.to_radians().sin_cos();
    let at = [(-sin * OUT) as f32, (-cos * OUT) as f32];
    let mut block = actor_at(
        &format!("{} ledge", ledge.name),
        cuboid(ledge.color, [1.6, HIGH, 2.4]),
        [at[0], HIGH / 2.0, at[1]],
    );
    block.components.placement_mut().rotation = [0.0, degrees as f32, 0.0];
    place(scene, library, block, None, false)?;
    let got = format!("{} pear", ledge.name.to_lowercase());
    let mut pear = actor_at(
        &format!("{} pear", ledge.name),
        cuboid("#F7E26B", [0.45, 0.6, 0.45]),
        [at[0], HIGH + 0.75, at[1]],
    );
    scripts(
        &mut pear,
        vec![
            strand(
                0,
                vec![
                    K::WhenSceneStarts,
                    when(is(&got, num(1.0)), vec![K::SetVisible { visible: false }]),
                ],
            ),
            strand(
                420,
                vec![
                    K::WhenCollision {
                        with: "Player".into(),
                        phase: super::super::ContactPhase::Enter,
                        scope: Default::default(),
                    },
                    when(
                        is(&got, num(0.0)),
                        vec![
                            set(&got, num(1.0)),
                            K::SaveVariable { name: got.clone() },
                            K::SetVisible { visible: false },
                            K::Broadcast {
                                name: "picked".into(),
                            },
                        ],
                    ),
                ],
            ),
            strand(
                840,
                vec![
                    K::WhenMessage {
                        name: "start over".into(),
                    },
                    set(&got, num(0.0)),
                    K::SaveVariable { name: got.clone() },
                    K::SetVisible { visible: true },
                ],
            ),
        ],
    );
    place(scene, library, pear, None, true)?;
    Ok(())
}

fn landmark(
    scene: &mut Scene,
    library: &MaterialLibrary,
    name: &str,
    [x, z]: [f32; 2],
) -> Result<(), String> {
    let mut block = |part: &str, color: &str, lo: [f32; 3], hi: [f32; 3]| {
        solid(
            scene,
            library,
            part,
            color,
            [x + lo[0], lo[1], z + lo[2]],
            [x + hi[0], hi[1], z + hi[2]],
        )
    };
    match name {
        "Well" => {
            block("Well", "#9AA5B1", [-0.8, 0.0, -0.8], [0.8, 0.9, 0.8])?;
            block("Well post", "#6B4F3A", [-0.1, 0.9, -0.1], [0.1, 2.0, 0.1])?;
            block("Well roof", "#C8553D", [-1.1, 2.0, -1.1], [1.1, 2.3, 1.1])
        }
        "Gate" => {
            block("Gate", "#F1F1EE", [-0.2, 0.0, -1.5], [0.2, 2.4, -1.1])?;
            block("Gate post", "#F1F1EE", [-0.2, 0.0, 1.1], [0.2, 2.4, 1.5])?;
            block("Gate beam", "#4F6D7A", [-0.2, 2.4, -1.5], [0.2, 2.8, 1.5])
        }
        "Hives" => {
            block("Hives", "#F2B134", [-0.45, 0.0, -0.45], [0.45, 1.5, 0.45])?;
            block("Hive east", "#E8C468", [0.7, 0.0, -0.4], [1.5, 1.1, 0.4])?;
            block("Hive west", "#E8C468", [-1.5, 0.0, -0.4], [-0.7, 1.1, 0.4])
        }
        _ => {
            block("Oak", "#5E4634", [-0.5, 0.0, -0.5], [0.5, 3.8, 0.5])?;
            block("Oak crown", "#4B7F52", [-2.2, 3.8, -2.2], [2.2, 6.2, 2.2])
        }
    }
}

/// What the words on the screen say, whatever the ground is.
fn signs(story: &str, keys: &str) -> Strand {
    let mut kinds = vec![K::WhenSceneStarts];
    kinds.extend(label("story", UiAnchor::TopLeft, 16.0, 16.0, 470.0, 128.0));
    kinds.push(write("story", Value::text(story)));
    kinds.extend(label("news", UiAnchor::Bottom, 0.0, -66.0, 620.0, 42.0));
    kinds.extend(label("keys", UiAnchor::Bottom, 0.0, -16.0, 820.0, 42.0));
    kinds.push(write("keys", Value::text(keys)));
    kinds.extend(label("tally", UiAnchor::TopRight, -16.0, 16.0, 240.0, 64.0));
    let pears = (LEDGES.iter())
        .map(|l| var(&format!("{} pear", l.name.to_lowercase())))
        .reduce(|a, b| op(Op::Add, vec![a, b]))
        .unwrap_or_else(|| num(0.0));
    let guess = op(Op::Join, vec![Value::text("\nYour guess: "), var("guess")]);
    kinds.push(forever(vec![
        write(
            "tally",
            join(vec![
                join(vec![Value::text("Pears "), pears]),
                join(vec![Value::text(" of 4"), guess]),
            ]),
        ),
        wait(0.1),
    ]));
    strand(0, kinds)
}

fn news(parts: Vec<Value>) -> K {
    let text = (parts.into_iter())
        .reduce(|a, b| join(vec![a, b]))
        .unwrap_or_else(|| Value::text(""));
    write("news", text)
}

/// Says which ledge the beam reaches, going by how far it points off each.
fn verdict(off: impl Fn(&Ledge) -> Value) -> Vec<K> {
    let mut kinds = vec![set("reached", Value::text("no"))];
    for ledge in &LEDGES {
        // Either end of a beam is as good a bridge as the other.
        let hit = op(
            Op::Or,
            vec![
                op(Op::Lt, vec![off(ledge), num(11.0)]),
                op(Op::Gt, vec![off(ledge), num(169.0)]),
            ],
        );
        kinds.push(when(hit, vec![set("reached", Value::text(ledge.name))]));
    }
    let end = either(
        op(Op::Eq, vec![var("guess"), var("reached")]),
        vec![news(vec![
            Value::text("The beam reaches the "),
            var("reached"),
            Value::text(" ledge, as you said it would."),
        ])],
        vec![news(vec![
            Value::text("The beam reaches the "),
            var("reached"),
            Value::text(" ledge. Walk over it, or take it round again."),
        ])],
    );
    kinds.push(either(
        is("reached", Value::text("no")),
        vec![write(
            "news",
            Value::text("The beam reaches no ledge like this. Take it round again."),
        )],
        vec![end],
    ));
    kinds
}

/// Keys every garden has.
fn common(next: &str) -> Vec<Strand> {
    let mut out = Vec::new();
    for (i, ledge) in LEDGES.iter().enumerate() {
        out.push(key(
            0,
            &(i + 1).to_string(),
            vec![set("guess", Value::text(ledge.name))],
        ));
    }
    out.push(key(
        0,
        "n",
        vec![K::SwitchScene {
            scene: Value::text(next),
            transition: Value::text("fade"),
        }],
    ));
    let all = (LEDGES.iter())
        .map(|l| is(&format!("{} pear", l.name.to_lowercase()), num(1.0)))
        .reduce(|a, b| op(Op::And, vec![a, b]))
        .unwrap_or_else(|| num(1.0));
    out.push(strand(
        0,
        vec![
            K::WhenMessage {
                name: "picked".into(),
            },
            either(
                all,
                vec![write(
                    "news",
                    Value::text("All four pears. You found the way to the gold ledge yourself."),
                )],
                vec![write("news", Value::text("One pear more."))],
            ),
        ],
    ));
    out
}

/// The keeper on real curved ground: the beam is a needle.
fn keeper(next: &str, story: &str) -> Vec<Strand> {
    let beam = || Value::text(BEAM);
    let carried = || read("needle_carried", &[]);
    let hands = |full: bool| {
        op(
            if full { Op::Neq } else { Op::Eq },
            vec![carried(), Value::text("")],
        )
    };
    let laid = either(
        hands(true),
        vec![write(
            "news",
            Value::text("It won't lie here. Try a little to one side."),
        )],
        vec![either(
            op(Op::Lt, vec![read("ground_distance", &["Mound"]), num(2.0)]),
            verdict(|l| read("needle_off", &[BEAM, &format!("{} ledge", l.name)])),
            vec![write(
                "news",
                Value::text("The beam lies here until you come back for it."),
            )],
        )],
    );
    let take = either(
        hands(false),
        vec![
            act("take_needle", vec![]),
            wait(0.1),
            either(
                hands(true),
                vec![write(
                    "news",
                    Value::text(
                        "The beam swings free over your head. Which ledge will it point at when you are back?",
                    ),
                )],
                vec![write(
                    "news",
                    Value::text("The beam is out of reach. Stand nearer its middle."),
                )],
            ),
        ],
        vec![act("lay_needle", vec![]), wait(0.1), laid],
    );
    let measure = vec![news(vec![
        Value::text("Since you took it up, the beam went "),
        whole(op(
            Op::from_name(crate::verbs::OPERATOR),
            vec![Value::text("needle_way"), beam()],
        )),
        Value::text(" m and turned "),
        whole(op(
            Op::from_name(crate::verbs::OPERATOR),
            vec![Value::text("needle_turned"), beam()],
        )),
        Value::text(" degrees to the left."),
    ])];
    let over = vec![
        act("needle_start_over", vec![]),
        K::Broadcast {
            name: "start over".into(),
        },
        set("guess", Value::text("none")),
        write("news", Value::text("Everything is back where it was.")),
    ];
    let mut out = vec![
        signs(story, KEYS),
        key(0, "e", vec![take]),
        key(0, "h", measure),
        key(0, "r", over),
    ];
    out.extend(common(next));
    out
}

const KEYS: &str = "WASD walk, Shift run, E take or lay the beam, 1 to 4 guess a ledge, H measure, R start over, N next garden";

/// The keeper in the ordinary engine: the turn of every way from one
/// landmark to another is typed in, and played when its end is reached.
fn typist(garden: &Garden, next: &str, story: &str) -> Result<Vec<Strand>, String> {
    let carrying = || is("held", num(1.0));
    let take = either(
        carrying(),
        vec![either(
            op(Op::Lt, vec![distance("Mound"), num(2.6)]),
            {
                let mut lay = vec![
                    set("beam angle", var("beam aim")),
                    set("held", num(0.0)),
                    wait(0.05),
                ];
                lay.extend(verdict(|l| {
                    let to = garden.turn(l.walk).unwrap_or_default();
                    // How far off, from 0 to 180.
                    let apart = op(Op::Sub, vec![var("beam aim"), num(to)]);
                    let wrapped = op(
                        Op::Mod,
                        vec![op(Op::Add, vec![apart, num(180.0)]), num(360.0)],
                    );
                    op(
                        Op::Math,
                        vec![Value::text("Abs"), op(Op::Sub, vec![wrapped, num(180.0)])],
                    )
                }));
                lay
            },
            vec![write(
                "news",
                Value::text("Here the beam can only be laid on the mound."),
            )],
        )],
        vec![either(
            op(Op::Lt, vec![distance("Mound"), num(3.4)]),
            vec![
                set("held", num(1.0)),
                set("last seen", Value::text("Mound")),
                write(
                    "news",
                    Value::text(
                        "The beam swings free over your head. Which ledge will it point at when you are back?",
                    ),
                ),
            ],
            vec![write(
                "news",
                Value::text("The beam is out of reach. Stand on the mound."),
            )],
        )],
    );
    let mut watch = vec![];
    for (to, _) in LANDMARKS {
        let mut came = vec![];
        for (from, _) in LANDMARKS.iter().filter(|(n, _)| *n != to) {
            let (a, b) = (garden.at(from), garden.at(to));
            let turn = route::forecast(&garden.by, &[a, b], 0.0)?.turned;
            came.push(when(
                is("last seen", Value::text(*from)),
                vec![K::ChangeVariable {
                    name: "beam aim".into(),
                    value: num((turn * 100.0).round() / 100.0),
                }],
            ));
        }
        came.push(set("last seen", Value::text(to)));
        watch.push(when(
            op(
                Op::And,
                vec![
                    op(Op::Neq, vec![var("last seen"), Value::text(to)]),
                    op(Op::Lt, vec![distance(to), num(3.4)]),
                ],
            ),
            came,
        ));
    }
    watch.push(when(
        op(Op::Lt, vec![distance("Mound"), num(3.4)]),
        vec![set("last seen", Value::text("Mound"))],
    ));
    watch.push(wait(0.05));
    let over = vec![
        set("held", num(0.0)),
        set("beam aim", num(0.0)),
        set("beam angle", num(0.0)),
        K::Broadcast {
            name: "start over".into(),
        },
        K::GoTo {
            x: num(START[0].into()),
            y: num(START[1].into()),
            z: num(START[2].into()),
        },
        set("guess", Value::text("none")),
        write("news", Value::text("Everything is back where it was.")),
    ];
    let measure = vec![news(vec![
        Value::text("The beam points "),
        whole(var("beam aim")),
        Value::text(" degrees to the left of where it began."),
    ])];
    let mut out = vec![
        signs(story, KEYS),
        key(0, "e", vec![take]),
        key(0, "h", measure),
        key(0, "r", over),
        strand(
            0,
            vec![
                K::WhenSceneStarts,
                forever(vec![when(carrying(), watch.clone()), wait(0.01)]),
            ],
        ),
    ];
    out.extend(common(next));
    Ok(out)
}

/// How tall the keeper is.
const TALL: f32 = 1.8;
/// Where the keeper starts, by the steps.
const START: [f32; 3] = [-5.0, 0.9, 0.0];

/// Builds the four gardens.
pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    let (mut project, library) = begin(name, mode, "long orchard", START)?;
    for actor in &mut project.active_scene_mut().actors {
        if let Some(ActorComponent::CharacterController { controller }) =
            actor.components.get_mut("CharacterController")
        {
            (controller.height, controller.radius) = (TALL, 0.35);
            controller.skin_width = 0.03;
        }
        if actor.name == "Player" {
            actor.components.set_visual(Visual::Capsule {
                color: "#2F6690".into(),
                radius: 0.35,
                height: TALL - 0.7,
            });
        }
    }
    for ledge in &LEDGES {
        let got = format!("{} pear", ledge.name.to_lowercase());
        super::super::genres::global(&mut project, &got, 0.0);
    }
    for (name, start) in [("guess", "none"), ("reached", "no"), ("last seen", "Mound")] {
        super::super::genres::global(&mut project, name, 0.0);
        if let Some(made) = project.globals.last_mut() {
            made.value = Evaluated::Text(start.into());
        }
    }
    for name in ["held", "beam aim", "beam angle"] {
        super::super::genres::global(&mut project, name, 0.0);
    }
    project.globals.retain(|v| v.name != "errands");
    let first = project.active_scene().id.clone();
    let mut ids = vec![first.clone()];
    for _ in 1..SCENES.len() {
        ids.push(project.duplicate_scene(&first)?);
    }
    for (id, name) in ids.iter().zip(SCENES) {
        project.rename_scene(id, name)?;
    }
    let gardens = [
        (
            Some(saddle()),
            saddle(),
            1.0,
            "#6F9E4C",
            "#7FA65A",
            "#CFE3EE",
        ),
        (
            Some(Geometry {
                curve: Curve::Flat,
                ..saddle()
            }),
            saddle(),
            1.0,
            "#8FA3A8",
            "#A9B5B0",
            "#DDE3E6",
        ),
        (Some(ball()), ball(), 0.62, "#C98B5E", "#B9A26A", "#F1DEC9"),
        (None, saddle(), 1.0, "#8D7FB0", "#A59CBF", "#DFD9EA"),
    ];
    for (i, (ground, by, scale, tree, grass, sky)) in gardens.into_iter().enumerate() {
        let garden = Garden {
            by,
            scale,
            tree,
            grass,
            sky,
        };
        let next = SCENES[(i + 1) % SCENES.len()];
        let scene = project.scene_mut(&ids[i]).ok_or("a garden went missing")?;
        fill(scene, &library, &garden, ground, next, STORIES[i])?;
    }
    project.set_active_scene(&first)?;
    project.set_default_scene(&first)?;
    Ok(finish(project, library))
}

const STORIES: [&str; 4] = [
    "The Long Orchard\nThe beam never turns in your hands. Carry it round and lay it on the mound as a bridge.\nRed: by the Well, then the Gate.\nBlue: by the Well, the Gate, the Hives and the Oak.\nGold: nobody wrote it down. Any way counts.",
    "The Flat Orchard\nThe same landmarks, as far from the clearing and in the same directions, on flat ground.\nCarry the beam any way round you like. Which ledges can it reach?",
    "The Round Orchard\nA small ball. Here the same walks turn the beam the other way.\nLook far enough ahead and you see things from behind, past the far side.\nClick a thing to hear its name, from either side.",
    "The Typed Orchard\nOrdinary flat ground, with the turn of each way from landmark to landmark typed into blocks.\nThe walks give what they give in the Long Orchard. Now cut a corner between landmarks.",
];

fn fill(
    scene: &mut Scene,
    library: &MaterialLibrary,
    garden: &Garden,
    ground: Option<Geometry>,
    next: &str,
    story: &str,
) -> Result<(), String> {
    let edge = ground.map_or(garden.by.edge, |g| g.edge);
    scene.world.background = garden.sky.into();
    // Overhead is overhead everywhere.
    scene.world.lighting.light_direction = [0.0, 1.0, 0.0];
    if let Some(ground) = ground {
        scene.world.geometry = ground;
    }
    stand(scene, library, garden, edge)?;
    let mut beam = actor_at(
        BEAM,
        cuboid("#B5651D", SIZE),
        [0.0, HIGH + SIZE[1] / 2.0, 0.0],
    );
    if ground.is_some() {
        beam.components.insert(ActorComponent::Needle {
            needle: NeedleSpec {
                height: OVERHEAD,
                ..NeedleSpec::default()
            },
        });
        place(scene, library, beam, None, false)?;
    } else {
        let at = |axis: &str| {
            op(
                Op::from_name("ActorPosition"),
                vec![Value::text("Player"), Value::text(axis)],
            )
        };
        let turn = K::SetRotation {
            axis: Axis::Y,
            degrees: var("beam angle"),
        };
        // It swings to its new direction rather than jumping there.
        let swing = K::ChangeVariable {
            name: "beam angle".into(),
            value: op(
                Op::Mul,
                vec![
                    op(Op::Sub, vec![var("beam aim"), var("beam angle")]),
                    num(0.08),
                ],
            ),
        };
        let over = OVERHEAD + SIZE[1] / 2.0 - 0.9;
        let follow = either(
            is("held", num(1.0)),
            vec![
                swing,
                K::GoTo {
                    x: at("X"),
                    y: op(Op::Add, vec![at("Y"), num(over.into())]),
                    z: at("Z"),
                },
                turn.clone(),
            ],
            vec![
                K::GoTo {
                    x: num(0.0),
                    y: num((HIGH + SIZE[1] / 2.0).into()),
                    z: num(0.0),
                },
                turn,
            ],
        );
        scripts(
            &mut beam,
            vec![strand(0, vec![K::WhenSceneStarts, forever(vec![follow])])],
        );
        place(scene, library, beam, Some(BodyType::Kinematic), false)?;
    }
    let strands = if ground.is_some() {
        keeper(next, story)
    } else {
        typist(garden, next, story)?
    };
    let side = -garden.side();
    let player = (scene.actors.iter_mut())
        .find(|a| a.name == "Player")
        .ok_or("the keeper went missing")?;
    scripts(player, strands);
    let at = player.components.placement_mut();
    at.position = [START[0] * side, START[1], START[2]];
    at.rotation = [0.0, -90.0 * side, 0.0];
    if let Some(ActorComponent::CharacterMotor { motor }) =
        player.components.get_mut("CharacterMotor")
    {
        // Ledges are there to be bridged, not jumped to.
        (motor.jump_height, motor.max_jumps) = (0.0, 0);
        motor.sprint_speed = 5.5;
    }
    if let Some(ActorComponent::Camera { camera }) = player.components.get_mut("Camera") {
        (camera.distance, camera.pitch) = (7.5, 26.0);
    }
    if ground.is_some_and(|g| g.curve == Curve::Spherical) {
        name_on_click(scene);
    }
    Ok(())
}

/// Every thing that stands says its name when it is clicked.
fn name_on_click(scene: &mut Scene) {
    for actor in &mut scene.actors {
        if actor.name == "Player" || actor.name == "Ground" {
            continue;
        }
        let said = format!("That is {}.", actor.name);
        actor.graph.push_strand(strand(
            1260,
            vec![K::WhenClicked, write("news", Value::text(said))],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curved::check;

    fn orchard() -> Project {
        crate::init();
        build("Long Orchard", Mode::ThreeD).unwrap()
    }

    #[test]
    fn every_garden_is_in_order() {
        let project = orchard();
        let found = check::problems(&project);
        let names: Vec<_> = project.scenes.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, SCENES);
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn whoever_stands_on_a_ledge_touches_its_pear() {
        let project = orchard();
        let scene = project.active_scene();
        let plan = scene.physics_plan(&project.physics);
        let mut ground = crate::curved::ground::Ground::new(
            &scene.world.geometry,
            &scene.actors,
            &plan,
            &project.physics.layers,
        );
        let id = |name: &str| scene.actors.iter().find(|a| a.name == name).unwrap();
        for ledge in &LEDGES {
            let [x, _, z] = id(&format!("{} ledge", ledge.name)).placement().position;
            let player = id("Player").id.clone();
            ground.put(&player, [x + 0.1, HIGH + 0.9, z], 0.0);
            let pear = &id(&format!("{} pear", ledge.name)).id;
            let on = ground.of(&player).iter().flat_map(|&i| ground.touching(i));
            let on: Vec<_> = on.map(|i| ground.things()[i].actor.as_str()).collect();
            assert!(on.contains(&pear.as_str()), "{}", ledge.name);
        }
    }

    #[test]
    fn the_walks_point_at_ledges_that_can_be_told_apart() {
        for (by, scale) in [(saddle(), 1.0), (ball(), 0.62)] {
            let garden = Garden {
                by,
                scale,
                tree: "",
                grass: "",
                sky: "",
            };
            let turns: Vec<f64> = (LEDGES.iter())
                .map(|l| garden.turn(l.walk).unwrap())
                .collect();
            for (i, a) in turns.iter().enumerate() {
                for b in &turns[..i] {
                    // A beam has two ends, so half a turn apart is the same.
                    let off = (a - b).rem_euclid(180.0);
                    assert!(off.min(180.0 - off) > 22.0, "{turns:?}");
                }
            }
            let trees = garden.trees().unwrap().len();
            assert!((4..=60).contains(&trees), "{scale}: {trees}");
        }
    }
}
