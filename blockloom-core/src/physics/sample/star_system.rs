//! A star, a planet and its moons that move by their own gravity. At the
//! landing on Seabright the moon Ember covers the whole sun a few minutes in,
//! and the far shore sees nothing of that. A pod flies between the two
//! grounds, each of which stands still in a scene of its own; its keys are
//! blocks like any others.

use super::super::genres::{actor_at, body, cuboid, finish, num, op, place, start, strand, var};
use super::super::presets::PlayerPreset;
use super::super::spec::BodyType;
use super::super::{ForceMode, MaterialLibrary};
use super::living::{act, join, key, label, read, write};
use super::round_worlds::{EMBER, FOOTHOLD, LANDING, SEABRIGHT, ember, seabright};
use super::ways::{not, wait, when};
use crate::blocks::VariableDef;
use crate::blocks::{InstructionKind as K, Strand};
use crate::celestial::kernel::doc::{Body, Climate, Orbit, Post, Region, Spin, Star, Start};
use crate::celestial::kernel::starter::{mass_for, power_for};
use crate::celestial::{System, ground_of};
use crate::components::ActorComponent;
use crate::living::spec::LivingSpec;
use crate::planet::kernel::Ground;
use crate::planet::kernel::sphere::{from_lat_lon, ground_axes};
use crate::planet::{PlanetSpec, Stands, actor_standing, on_ground};
use crate::project::{Actor, Project, Scene};
use crate::scene::{Mode, Visual};
use crate::ui::UiAnchor;
use crate::value::{Evaluated, Op, Value};
use serde_json::json;
use std::sync::Arc;

pub const SUN: &str = "star-1";
pub const TOWER: &str = "body-2";
/// Where nobody sees the eclipse of the landing.
pub const FAR_SHORE: [f64; 2] = [-14.0, -2.0];
/// What the pod flies with at most, metres a second squared.
const PUSH: f64 = 60.0;
/// Metres from Ember's middle at which the pod changes over to its scene,
/// and to get back out. Apart, so nobody flips to and fro.
const OVER: f64 = 5000.0;
const BACK: f64 = 6000.0;

/// The system. The moon's orbit is laid so that its first shadow falls on
/// the landing at noon, 290 seconds in.
pub fn system() -> System {
    let far = 340_000.0;
    let orbit = |around: &str, size, along, tilt, node| {
        Start::Orbit(Orbit {
            around: around.into(),
            size,
            along,
            tilt,
            node,
            ..Orbit::default()
        })
    };
    let ground = |planet: &crate::planet::Planet, start, spin, climate| {
        let ground = ground_of(planet);
        Body {
            id: ground.body,
            name: ground.name,
            mass: mass_for(ground.surface, ground.radius),
            radius: ground.radius,
            start,
            spin,
            climate,
            ..Body::default()
        }
    };
    let day = Spin {
        day: 1200.0,
        lean: 14.0,
        start: 0.675,
        ..Spin::default()
    };
    let post = |id: &str, name: &str, body: &str, at| Post {
        id: id.into(),
        name: name.into(),
        body: body.into(),
        at,
    };
    System {
        name: "Seabright's sun".into(),
        made: 5,
        bodies: vec![
            Body {
                id: SUN.into(),
                name: "Sun".into(),
                mass: 6.0e19,
                radius: 5200.0,
                color: [1.0, 0.9, 0.7],
                star: Some(Star {
                    power: power_for(1361.0, far),
                    heat: 5800.0,
                    life: None,
                }),
                ..Body::default()
            },
            ground(
                &seabright(),
                orbit(SUN, far, 0.0, 0.0, 0.0),
                day,
                Some(Climate::default()),
            ),
            ground(
                &ember(),
                orbit(SEABRIGHT, 11_000.0, 0.7774, 12.0, 168.17),
                Spin {
                    day: 2400.0,
                    lean: 4.0,
                    ..Spin::default()
                },
                None,
            ),
            Body {
                id: TOWER.into(),
                name: "Watchtower".into(),
                mass: 2.0e6,
                radius: 9.0,
                color: [0.35, 0.37, 0.42],
                start: orbit(SEABRIGHT, 3600.0, 0.62, 34.0, 60.0),
                ..Body::default()
            },
        ],
        posts: vec![
            post("post-3", "Landing camp", SEABRIGHT, LANDING),
            post("post-4", "Far shore", SEABRIGHT, FAR_SHORE),
            post("post-5", "Foothold", EMBER, FOOTHOLD),
        ],
        regions: vec![Region {
            region: "camp".into(),
            post: "post-3".into(),
            light: "light".into(),
            warmth: "warmth".into(),
            shade: "shade".into(),
        }],
        ..System::default()
    }
}

/// A camp whose barley grows by the light it got, wherever the player is.
fn camp() -> LivingSpec {
    serde_json::from_value(json!({
        "enabled": true,
        "clock": {"tick_millis": 1000, "day_ticks": 1200, "seed": 3, "away": false},
        "resources": [{"id": "barley"}],
        "regions": [
            {"id": "camp", "name": "Landing camp", "center": [0, 0, 0], "radius": 40,
                "stock": {"barley": 4}, "room": {"barley": 9000},
                "fields": {"light": 0, "warmth": 0, "shade": 0, "sap": 0, "state": "waiting"}},
        ],
        "rules": [
            // Every beat of the star system is ten of its seconds.
            {"id": "grow", "name": "Barley grows by light", "trigger": {"on": "every", "ticks": 10}, "quiet": true,
                "if": "field.warmth > 200 and field.light > 0", "steps": [
                    {"do": "set", "field": "sap", "value": "field.sap + field.light / 1000"},
                    {"do": "make", "resource": "barley", "amount": "field.sap / 20"},
                    {"do": "set", "field": "sap", "value": "field.sap - field.sap / 20 * 20"},
                    {"do": "set", "field": "state", "value": "\"growing\""}],
                "else": [{"do": "set", "field": "state", "value": "\"resting\""}]},
            {"id": "dark", "name": "The sun went out", "trigger": {"on": "every", "ticks": 10}, "phase": "weather", "quiet": true,
                "if": "field.shade > 500", "steps": [
                    {"do": "set", "field": "state", "value": "\"in the moon's shadow\""}]},
        ],
    }))
    .expect("the sample's own world")
}

const AXES: [&str; 3] = ["x", "y", "z"];

fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.into(),
        value,
    }
}
fn add(a: Value, b: Value) -> Value {
    op(Op::Add, vec![a, b])
}
fn sub(a: Value, b: Value) -> Value {
    op(Op::Sub, vec![a, b])
}
fn mul(a: Value, b: Value) -> Value {
    op(Op::Mul, vec![a, b])
}
fn div(a: Value, b: Value) -> Value {
    op(Op::Div, vec![a, b])
}
fn more(a: Value, b: Value) -> Value {
    op(Op::Gt, vec![a, b])
}
fn ask(name: &str, args: &[&str]) -> Value {
    op(
        Op::from_name(name),
        args.iter().map(|a| Value::text(*a)).collect(),
    )
}
fn root(square: Value) -> Value {
    op(Op::Math, vec![Value::text("Sqrt"), square])
}
/// The length of what three variables hold.
fn length(name: &str) -> Value {
    let square = |axis: &str| {
        let v = var(&format!("{name} {axis}"));
        mul(v.clone(), v)
    };
    root(add(add(square("x"), square("y")), square("z")))
}
fn held(key: &str) -> Value {
    ask("KeyDown", &[key])
}

/// What the pod does in one step of the game: look where everybody is, work
/// out how fast it should go and which way, and push towards that.
fn fly() -> Vec<K> {
    let mut run = Vec::new();
    for (body, name) in [("Seabright", "sea"), ("Ember", "red")] {
        for axis in AXES {
            let here = ask("MyPosition", &[&axis.to_uppercase()]);
            let there = read("body_place", &[axis, body]);
            run.push(set(&format!("{name} {axis}"), sub(there, here)));
        }
        run.push(set(&format!("{name} far"), length(name)));
    }
    run.push(set("sea over", sub(var("sea far"), num(2000.0))));
    run.push(set("red over", sub(var("red far"), num(620.0))));
    // Down is towards whoever's ground is nearer.
    run.push(K::IfElse {
        condition: more(var("red over"), var("sea over")),
        then_body: body(nearest("sea", "Seabright")),
        else_body: body(nearest("red", "Ember")),
    });
    // Near the ground it goes slowly by itself.
    run.push(set("pace", add(num(3.0), mul(var("over"), num(0.28)))));
    run.push(when(
        more(var("pace"), num(360.0)),
        vec![set("pace", num(360.0))],
    ));
    for axis in AXES {
        run.push(set(&format!("go {axis}"), num(0.0)));
    }
    let mut steer = |held_key: &str, way: &dyn Fn(&str) -> Value| {
        let go = (AXES.iter())
            .map(|axis| {
                let name = format!("go {axis}");
                set(&name, add(var(&name), way(axis)))
            })
            .collect();
        run.push(when(held(held_key), go));
    };
    let eye = |axis: &str| ask("CameraDirection", &[&axis.to_uppercase()]);
    steer("w", &eye);
    steer("s", &|axis| mul(eye(axis), num(-1.0)));
    steer("space", &|axis| {
        mul(var(&format!("down {axis}")), num(-1.0))
    });
    steer("c", &|axis| var(&format!("down {axis}")));
    steer("e", &|axis| {
        div(var(&format!("red {axis}")), var("red far"))
    });
    steer("q", &|axis| {
        div(var(&format!("sea {axis}")), var("sea far"))
    });
    // What it lacks to that speed, and the pull it has to hold up against.
    let mut push = Vec::new();
    for axis in AXES {
        let lacks = sub(
            mul(var(&format!("go {axis}")), var("pace")),
            ask("Velocity", &["", &axis.to_uppercase()]),
        );
        let holds = mul(
            var(&format!("down {axis}")),
            read("planet_pull", &["myself"]),
        );
        push.push(set(
            &format!("push {axis}"),
            sub(mul(lacks, num(1.4)), holds),
        ));
    }
    push.push(set("push", length("push")));
    push.push(set("share", num(1.0)));
    push.push(when(
        more(var("push"), num(PUSH)),
        vec![set("share", div(num(PUSH), var("push")))],
    ));
    let part = |axis: &str| mul(var(&format!("push {axis}")), var("share"));
    push.push(K::AddForce {
        mode: ForceMode::Acceleration,
        x: part("x"),
        y: part("y"),
        z: part("z"),
    });
    run.push(when(op(Op::Eq, vec![var("engine"), num(1.0)]), push));
    // And over to the other ground when that one is the nearer by far.
    let at = |scene: &str| op(Op::Eq, vec![var("scene"), Value::text(scene)]);
    let cross = |scene: &str, far: Value| {
        when(
            op(
                Op::And,
                vec![
                    at(if scene == "Ember" {
                        "Seabright"
                    } else {
                        "Ember"
                    }),
                    far,
                ],
            ),
            vec![
                set("scene", Value::text(scene)),
                act("system_cross", vec![Value::text(scene)]),
            ],
        )
    };
    run.push(cross("Ember", more(num(OVER), var("red far"))));
    run.push(cross("Seabright", more(var("red far"), num(BACK))));
    run
}

fn nearest(name: &str, scene: &str) -> Vec<K> {
    let mut all: Vec<K> = (AXES.iter())
        .map(|axis| {
            let way = div(var(&format!("{name} {axis}")), var(&format!("{name} far")));
            set(&format!("down {axis}"), way)
        })
        .collect();
    // Out of reach of the scene's own ground only the sky knows.
    all.push(K::IfElse {
        condition: op(Op::Eq, vec![var("scene"), Value::text(scene)]),
        then_body: body(vec![set("over", read("planet_height", &["myself"]))]),
        else_body: body(vec![set("over", var(&format!("{name} over")))]),
    });
    all
}

fn tenth(value: Value) -> Value {
    let whole = op(Op::Round, vec![mul(value, num(10.0))]);
    div(whole, num(10.0))
}
fn whole(value: Value) -> Value {
    op(Op::Round, vec![value])
}

const KEYS: &str = "W, S: fly where you look. Space, C: up, down.\nHold E: to Ember. Hold Q: to Seabright.\nG: engine. J: save. N: start over.\n1 pod, 2 camp, 3 far shore, 4 watchtower.\n[ ]: time slower, faster. P: hold time.\nL: dim the sun. H: halve Ember's mass.";

fn board() -> Vec<K> {
    let mut told = vec![K::WhenSceneStarts];
    told.extend(label("hint", UiAnchor::TopLeft, 16.0, 16.0, 440.0, 160.0));
    told.extend(label(
        "board",
        UiAnchor::TopRight,
        -16.0,
        16.0,
        440.0,
        180.0,
    ));
    told.push(write("hint", Value::text(KEYS)));
    let light = |who: &str| {
        join(vec![
            whole(read("system_light", &["light", who])),
            Value::text(" W/m2, "),
            whole(mul(
                read("system_light", &["share of the sun", who]),
                num(100.0),
            )),
            Value::text("% of the sun"),
        ])
    };
    told.push(K::Forever {
        body: body(vec![
            write(
                "board",
                join(vec![
                    Value::text("System time "),
                    whole(read("system_number", &["seconds"])),
                    Value::text(" s, "),
                    read("system_number", &["speed"]),
                    Value::text(" times, "),
                    read("system_number", &["state"]),
                    Value::text("\nHere "),
                    light("myself"),
                    Value::text("\nOver the ground "),
                    tenth(var("over")),
                    Value::text(" m\nEmber "),
                    whole(read("body_number", &["distance", "Ember"])),
                    Value::text(" m away, Seabright "),
                    whole(read("body_number", &["distance", "Seabright"])),
                    Value::text(" m\nSeabright is "),
                    tenth(read("body_number", &["warmth", "Seabright"])),
                    Value::text(" degrees\nBarley at the camp: "),
                    read("living_stock", &["barley", "camp"]),
                    Value::text(", "),
                    read("living_field", &["state", "camp"]),
                    Value::text("\n"),
                    read("system_number", &["last event"]),
                ]),
            ),
            wait(0.1),
        ]),
    });
    told
}

/// The pod's strands. It comes along from scene to scene, blocks and all.
fn pod_strands() -> Vec<Strand> {
    let pace = |up: bool| {
        let now = read("system_number", &["speed"]);
        let next = if up {
            mul(now, num(10.0))
        } else {
            div(now, num(10.0))
        };
        vec![
            set("next", next),
            when(more(num(1.0), var("next")), vec![set("next", num(1.0))]),
            when(
                more(var("next"), num(1000.0)),
                vec![set("next", num(1000.0))],
            ),
            act("system_speed", vec![var("next")]),
        ]
    };
    let flip = |name: &str, on: Vec<K>, off: Vec<K>| {
        let mut then = vec![set(name, num(0.0))];
        then.extend(off);
        let mut other = vec![set(name, num(1.0))];
        other.extend(on);
        vec![K::IfElse {
            condition: op(Op::Eq, vec![var(name), num(1.0)]),
            then_body: body(then),
            else_body: body(other),
        }]
    };
    let change = |what: &str, who: &str, by: f64| {
        let now = read(
            "body_number",
            &[if what == "mass" { "mass" } else { "power" }, who],
        );
        vec![act(
            "system_change",
            vec![Value::text(what), Value::text(who), mul(now, num(by))],
        )]
    };
    let mut keep = vec![set("kept", num(1.0))];
    for axis in AXES {
        keep.push(set(
            &format!("kept {axis}"),
            ask("MyPosition", &[&axis.to_uppercase()]),
        ));
    }
    keep.push(set("kept scene", var("scene")));
    for name in ["kept", "kept x", "kept y", "kept z", "kept scene"] {
        keep.push(K::SaveVariable { name: name.into() });
    }
    keep.push(K::Say {
        text: Value::text("Saved"),
    });
    // Once at the start of a run: back to where it was saved.
    let mut begin = vec![K::WhenSceneStarts];
    begin.push(when(
        op(
            Op::And,
            vec![
                op(Op::Eq, vec![var("begun"), num(0.0)]),
                op(Op::Eq, vec![var("kept"), num(1.0)]),
            ],
        ),
        vec![
            set("begun", num(1.0)),
            K::IfElse {
                condition: op(Op::Eq, vec![var("kept scene"), Value::text("Ember")]),
                then_body: body(vec![
                    set("scene", Value::text("Ember")),
                    set("put", num(1.0)),
                    K::SwitchScene {
                        scene: Value::text("Ember"),
                        transition: Value::text("Cut"),
                    },
                ]),
                else_body: body(vec![set("put", num(1.0))]),
            },
        ],
    ));
    begin.push(set("begun", num(1.0)));
    let put = vec![
        K::WhenSceneStarts,
        K::WaitUntil {
            condition: op(Op::Eq, vec![var("begun"), num(1.0)]),
        },
        when(
            op(
                Op::And,
                vec![
                    op(Op::Eq, vec![var("put"), num(1.0)]),
                    op(Op::Eq, vec![var("scene"), ask("CurrentScene", &[])]),
                ],
            ),
            vec![
                set("put", num(0.0)),
                K::GoTo {
                    x: var("kept x"),
                    y: var("kept y"),
                    z: var("kept z"),
                },
                K::SetVelocity {
                    x: num(0.0),
                    y: num(0.0),
                    z: num(0.0),
                },
            ],
        ),
    ];
    let look = |who: f64| vec![set("watching", num(who))];
    vec![
        strand(0, board()),
        strand(700, begin),
        strand(1100, put),
        strand(
            1500,
            vec![K::WhenSceneStarts, K::Forever { body: body(fly()) }],
        ),
        strand(2300, watch(1.0)),
        key(2700, "g", flip("engine", vec![], vec![])),
        key(3000, "]", pace(true)),
        key(3400, "[", pace(false)),
        key(
            3800,
            "p",
            flip(
                "held",
                vec![act("system_pause", vec![Value::text("pause")])],
                vec![act("system_pause", vec![Value::text("resume")])],
            ),
        ),
        key(
            4200,
            "l",
            flip(
                "dim",
                change("power", "Sun", 0.5),
                change("power", "Sun", 2.0),
            ),
        ),
        key(4600, "h", change("mass", "Ember", 0.5)),
        key(5000, "j", keep),
        key(
            5400,
            "n",
            vec![act("system_pause", vec![Value::text("start over")])],
        ),
        key(5800, "1", look(1.0)),
        key(6100, "2", look(2.0)),
        key(6400, "3", look(3.0)),
        key(6700, "4", look(4.0)),
    ]
}

/// Takes the picture while the number of this one is picked, and lets go of
/// it after.
fn watch(number: f64) -> Vec<K> {
    let mine = || op(Op::Eq, vec![var("watching"), num(number)]);
    vec![
        K::WhenSceneStarts,
        K::Forever {
            body: body(vec![
                K::WaitUntil { condition: mine() },
                K::AttachComponent {
                    component: "Camera".into(),
                },
                K::WaitUntil {
                    condition: not(mine()),
                },
                K::DetachComponent {
                    component: "Camera".into(),
                },
            ]),
        },
    ]
}

fn camera(view: crate::components::CameraView, distance: f32, pitch: f32) -> ActorComponent {
    ActorComponent::Camera {
        camera: crate::components::CameraAttach {
            view,
            distance,
            pitch,
            offset: [0.0, 1.0, 0.0],
            ..Default::default()
        },
    }
}

/// Somebody who only looks on.
fn observer(name: &str, color: &str, number: f64, distance: f32, pitch: f32) -> Actor {
    let look = Visual::Capsule {
        color: color.into(),
        radius: 0.35,
        height: 1.75,
    };
    let mut actor = actor_at(name, look, [0.0; 3]);
    let view = crate::components::CameraView::ThirdPerson;
    actor.components.insert(camera(view, distance, pitch));
    actor.components.insert(ActorComponent::PlayerCamera {
        player_camera: crate::player_camera::PlayerCameraSpec {
            min_pitch: -89.0,
            max_pitch: 89.0,
            ..Default::default()
        },
    });
    actor.graph.strands = vec![Arc::new(strand(0, watch(number)))];
    actor
}

fn sky_actor(planet: &crate::planet::Planet) -> Actor {
    let mut actor = crate::planet::actor_for(planet);
    actor.components.placement_mut().position = [0.0; 3];
    actor.components.insert(ActorComponent::Planet {
        planet: PlanetSpec {
            body: planet.body.clone(),
            stands: Stands::Sky,
            ..PlanetSpec::default()
        },
    });
    actor
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the star system template is 3D only".to_string());
    }
    let (mut sea, red) = (seabright(), ember());
    if let Some(clouds) = &mut sea.clouds {
        // So the eclipse is seen.
        clouds.cover = 0.18;
    }
    let grounds = [&sea, &red].map(|p| Ground::new(Arc::new(p.clone())));
    let (mut project, library, old) = start(name, mode, PlayerPreset::ThirdPerson3d, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
    })?;
    project.planets = vec![sea.clone(), red.clone()];
    project.celestial = Some(system());
    project.living = camp();
    for (name, value) in [
        ("watching", Evaluated::Number(1.0)),
        ("scene", Evaluated::Text("Seabright".into())),
        ("begun", Evaluated::Number(0.0)),
        ("put", Evaluated::Number(0.0)),
    ] {
        project.globals.push(VariableDef {
            name: name.into(),
            value,
        });
    }
    let first = project.active_scene.clone();
    project.rename_scene(&first, "Seabright")?;
    let scene = project.active_scene_mut();
    scene.world.background = "#000000".into();
    // What a full sun comes to in the picture.
    scene.world.lighting.illuminance = 21_000.0;
    let player_camera = (scene.actor(&old)).and_then(|a| a.components.get("PlayerCamera").cloned());
    scene.remove_actor(&old);
    let mut red_scene = scene.clone();

    let home = actor_standing(&sea, LANDING, &grounds[0]);
    let mut put = |name: &str, color: &str, size: [f32; 3], at: [f64; 3]| {
        let mut actor = actor_at(name, cuboid(color, size), [0.0; 3]);
        on_ground(&mut actor, &home, &grounds[0], at);
        place(scene, &library, actor, None, false).map(|_| ())
    };
    put("Pad", "#C9CED6", [15.0, 0.5, 15.0], [0.0, 0.0, 0.05])?;
    put("Hut", "#8A5A3C", [5.0, 3.0, 4.0], [13.0, -14.0, 1.3])?;
    put("Hut roof", "#4A3429", [5.8, 0.4, 4.8], [13.0, -14.0, 2.95])?;
    for (k, [north, east]) in [[6.6, 6.6], [6.6, -6.6], [-6.6, 6.6], [-6.6, -6.6]]
        .into_iter()
        .enumerate()
    {
        let name = format!("Pad post {}", k + 1);
        put(&name, "#F2A541", [0.4, 1.6, 0.4], [north, east, 0.8])?;
    }
    let pod = pod(scene, &library, player_camera)?;
    if let Some(actor) = scene.actor_mut(&pod) {
        on_ground(actor, &home, &grounds[0], [0.0, 0.0, 1.5]);
    }
    let mut near = observer("Camp observer", "#3E7CB1", 2.0, 9.0, -12.0);
    on_ground(&mut near, &home, &grounds[0], [-12.0, 9.0, 0.9]);
    scene.add_actor(near);
    let mut far = observer("Far observer", "#D1495B", 3.0, 9.0, -12.0);
    let [north, east] = along(LANDING, FAR_SHORE, &grounds[0]);
    on_ground(&mut far, &home, &grounds[0], [north, east, 0.9]);
    scene.add_actor(far);
    let mut tower = observer("Watchtower crew", "#AAB2C0", 4.0, 90.0, 62.0);
    tower.components.set_visible(false);
    tower.graph.strands.push(Arc::new(strand(
        420,
        vec![
            K::WhenSceneStarts,
            K::Forever {
                body: body(vec![K::GoTo {
                    x: read("body_place", &["x", "Watchtower"]),
                    y: read("body_place", &["y", "Watchtower"]),
                    z: read("body_place", &["z", "Watchtower"]),
                }]),
            },
        ],
    )));
    scene.add_actor(tower);
    scene.add_actor(home);
    scene.add_actor(sky_actor(&red));

    // The moon's own scene, which the pod comes into while it flies.
    let fresh = Scene::new("Ember", mode);
    red_scene.id = fresh.id;
    red_scene.name = fresh.name;
    red_scene.path = fresh.path;
    let scene = &mut red_scene;
    let home = actor_standing(&red, FOOTHOLD, &grounds[1]);
    for (name, color, size, at) in [
        ("Ember pad", "#B8BCC4", [15.0, 0.5, 15.0], [0.0, 0.0, 0.05]),
        ("Beacon", "#E8C547", [0.6, 9.0, 0.6], [9.0, 9.0, 4.4]),
        ("Shelter", "#D7DAE0", [5.0, 2.6, 3.4], [12.0, -9.0, 1.2]),
    ] {
        let mut actor = actor_at(name, cuboid(color, size), [0.0; 3]);
        on_ground(&mut actor, &home, &grounds[1], at);
        place(scene, &library, actor, None, false)?;
    }
    scene.add_actor(home);
    scene.add_actor(sky_actor(&sea));
    project.scenes.push(red_scene);
    Ok(finish(project, library))
}

/// Metres north and east along the ground from one place to another, as
/// `on_ground` counts them.
fn along(from: [f64; 2], to: [f64; 2], ground: &Ground) -> [f64; 2] {
    let (a, b) = (from_lat_lon(from), from_lat_lon(to));
    let (east, north) = ground_axes(a);
    let side = (b - a * a.dot(b)).normalize();
    let far = a.angle_between(b) * (ground.radius() + ground.height(a));
    [side.dot(north) * far, side.dot(east) * far]
}

/// The pod: something round and heavy with a camera behind it.
fn pod(
    scene: &mut Scene,
    library: &MaterialLibrary,
    player_camera: Option<ActorComponent>,
) -> Result<String, String> {
    let look = Visual::Sphere {
        color: "#F4A340".into(),
        radius: 1.2,
    };
    let id = place(
        scene,
        library,
        actor_at("Pod", look, [0.0; 3]),
        Some(BodyType::Dynamic),
        false,
    )?;
    if let Some(mut body) = (scene.actor(&id)).and_then(|a| a.components.rigidbody().cloned()) {
        body.max_linear_velocity = 4000.0;
        body.angular_damping = 3.0;
        body.collision_detection = super::super::CollisionDetection::Continuous;
        scene.set_rigidbody(&id, body, library)?;
    }
    let actor = scene.actor_mut(&id).ok_or("The pod is gone")?;
    let view = crate::components::CameraView::ThirdPerson;
    actor.components.insert(camera(view, 11.0, 12.0));
    let mut spec = match player_camera {
        Some(ActorComponent::PlayerCamera { player_camera }) => player_camera,
        _ => Default::default(),
    };
    (spec.min_pitch, spec.max_pitch) = (-89.0, 89.0);
    actor.components.insert(ActorComponent::PlayerCamera {
        player_camera: spec,
    });
    actor.components.insert(ActorComponent::Persist);
    let number = |v: f64| Evaluated::Number(v);
    let mut vars: Vec<(String, Evaluated)> = [
        "over", "pace", "push", "share", "next", "held", "dim", "kept", "sea far", "red far",
        "sea over", "red over",
    ]
    .map(|n| (n.to_string(), number(0.0)))
    .into();
    vars.push(("engine".into(), number(1.0)));
    vars.push(("kept scene".into(), Evaluated::Text(String::new())));
    for name in ["sea", "red", "down", "go", "push", "kept"] {
        vars.extend(AXES.map(|axis| (format!("{name} {axis}"), number(0.0))));
    }
    actor.graph.variables = (vars.into_iter())
        .map(|(name, value)| VariableDef { name, value })
        .collect();
    actor.graph.strands = pod_strands().into_iter().map(Arc::new).collect();
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::celestial::kernel::forecast::next_eclipse;
    use crate::celestial::kernel::run::Run;

    #[test]
    fn it_holds_together() {
        let project = build("x", Mode::ThreeD).unwrap();
        assert_eq!(crate::planet::troubles(&project), [""; 0]);
        let found = crate::celestial::check(&project);
        assert!(found.iter().all(|t| !t.stops), "{found:?}");
        assert_eq!(project.scenes.len(), 2);
    }

    #[test]
    fn the_first_eclipse_is_whole_at_the_landing_and_not_seen_far_off() {
        let run = Run::new(Arc::new(system()), vec![SEABRIGHT.into(), EMBER.into()]).unwrap();
        let next = |at| next_eclipse(&run, SEABRIGHT, at, 400.0, u64::MAX / 8).unwrap();
        let eclipse = next(LANDING).unwrap();
        assert!((250.0..320.0).contains(&eclipse.begins), "{eclipse:?}");
        assert_eq!(eclipse.left, 0.0);
        assert_eq!(next(FAR_SHORE), None);
    }
}
