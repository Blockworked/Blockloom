//! A valley laid out with corridors: a road with a hill and a bridge, rails
//! that close on themselves, a river, and a footpath through a pipe over the
//! water back to where it began. A railcar and a van run them on blocks, and
//! a sign reads the way back to the station from wherever the player is.

use super::super::genres::{actor_at, body, cuboid, finish, num, op, place, start, strand, var};
use super::super::presets::PlayerPreset;
use super::super::spec::{BodyType, ColliderShape, ColliderSpec};
use crate::blocks::InstructionKind as K;
use crate::components::ActorComponent;
use crate::corridor::kernel::attach::{AttachShape, Attachment};
use crate::corridor::kernel::{Ends, Inputs, Knot, compile};
use crate::corridor::{Corridor, Join, JoinEnd, Path, Preset, Track, Upright, ground, measure};
use crate::project::{Actor, Project};
use crate::scene::{Mode, Placement, Visual};
use crate::terrain::{Heightfield, LayerRules, TerrainLayer, TerrainSpec, store};
use crate::ui::{UiAnchor, UiProp};
use crate::value::{Op, Value};
use std::sync::Arc;

const SIDE: u32 = 257;
const SIZE: f32 = 256.0;
const HEIGHT: f32 = 48.0;
/// The bottom of what the ground can come to.
const FLOOR: f32 = -8.0;

struct Way {
    name: &'static str,
    preset: Preset,
    closed: bool,
    /// Where it goes, how wide and how far it leans.
    knots: &'static [([f32; 3], f32, f32)],
    /// Its end, and the one it joins there with how far along that is.
    joins: &'static [(JoinEnd, &'static str, f32)],
}

/// Past any end, which means the end.
const END: f32 = 100_000.0;

/// In the order they shape the ground, so the paths give way to the road and
/// the rails and the river keep their beds.
const WAYS: [Way; 6] = [
    Way {
        name: "Hill path",
        preset: Preset::Path,
        closed: false,
        knots: &[
            ([-2.6, 8.1, -40.0], 1.0, 0.0),
            ([-20.0, 10.5, -56.0], 1.0, 0.0),
            ([-44.0, 9.5, -58.0], 1.0, 0.0),
            ([-58.0, 7.0, -44.0], 1.0, 0.0),
            ([-60.0, 5.6, -31.0], 1.0, 0.0),
        ],
        joins: &[(JoinEnd::Start, "Valley road", 126.0)],
    },
    Way {
        name: "Station path",
        preset: Preset::Path,
        closed: false,
        knots: &[
            ([-55.0, 5.6, 12.0], 1.0, 0.0),
            ([-51.0, 5.6, 24.0], 1.0, 0.0),
            ([-48.0, 5.62, 32.2], 1.0, 0.0),
            ([-45.0, 5.8, 41.0], 1.0, 0.0),
            ([-38.0, 7.02, 54.0], 1.0, 0.0),
            ([-34.6, 7.18, 61.8], 1.0, 0.0),
        ],
        joins: &[
            (JoinEnd::Start, "River pipe", END),
            (JoinEnd::End, "Valley road", 0.0),
        ],
    },
    Way {
        name: "Valley road",
        preset: Preset::Road,
        closed: false,
        knots: &[
            ([-34.0, 7.2, 62.0], 1.0, 0.0),
            ([-8.0, 9.0, 56.0], 1.0, 0.0),
            ([2.0, 11.8, 36.0], 1.0, 0.0),
            ([2.0, 11.6, 14.0], 1.0, 0.0),
            ([-1.0, 9.6, -12.0], 1.0, 0.0),
            ([0.0, 8.0, -38.0], 1.0, 4.0),
            ([18.0, 8.4, -62.0], 1.0, -5.0),
            ([52.0, 11.0, -72.0], 1.0, 0.0),
            ([84.0, 14.0, -54.0], 1.0, 0.0),
            ([92.0, 15.0, -30.0], 1.4, 0.0),
        ],
        joins: &[],
    },
    Way {
        name: "Valley railway",
        preset: Preset::Rails,
        closed: true,
        knots: &[
            ([0.0, 5.2, 28.0], 1.0, 0.0),
            ([50.0, 5.4, 32.0], 1.0, 0.0),
            ([82.0, 6.4, 58.0], 1.0, -5.0),
            ([52.0, 7.4, 86.0], 1.0, 0.0),
            ([0.0, 7.6, 92.0], 1.0, 0.0),
            ([-52.0, 7.2, 86.0], 1.0, 0.0),
            ([-80.0, 6.2, 58.0], 1.0, -5.0),
            ([-50.0, 5.4, 32.0], 1.0, 0.0),
        ],
        joins: &[],
    },
    Way {
        name: "River pipe",
        preset: Preset::Pipe,
        closed: false,
        knots: &[
            ([-60.0, 6.9, -31.0], 1.0, 0.0),
            ([-58.0, 7.6, -10.0], 1.0, 0.0),
            ([-55.0, 6.9, 12.0], 1.0, 0.0),
        ],
        joins: &[(JoinEnd::Start, "Hill path", END)],
    },
    Way {
        name: "Valley river",
        preset: Preset::River,
        closed: false,
        knots: &[
            ([-127.0, 3.0, -20.0], 1.0, 0.0),
            ([-84.0, 2.6, -6.0], 1.0, 0.0),
            ([-42.0, 2.1, -14.0], 1.1, 0.0),
            ([0.0, 1.7, -4.0], 1.0, 0.0),
            ([42.0, 1.3, -8.0], 1.3, 0.0),
            ([84.0, 0.8, 4.0], 1.2, 0.0),
            ([127.0, 0.3, -4.0], 1.2, 0.0),
        ],
        joins: &[],
    },
];

fn corridor(way: &Way) -> Corridor {
    let mut corridor = Corridor::starter(way.preset);
    let mut path = Path::default();
    for (at, width, bank) in way.knots {
        path.push(Knot {
            width: *width,
            bank: *bank,
            ..Knot::at(*at)
        });
    }
    path.closed = way.closed;
    if way.preset == Preset::Pipe {
        path.upright = Upright::Carried;
    }
    corridor.source.path = path;
    corridor.joins = way
        .joins
        .iter()
        .map(|(end, to, at)| Join {
            end: *end,
            to: (*to).to_string(),
            at: *at,
        })
        .collect();
    if way.preset == Preset::Road {
        let along = |name: &str, size, every, offset, both_sides, start, stop| Attachment {
            name: name.into(),
            shape: AttachShape::Box {
                size,
                surface: "Side".into(),
            },
            every,
            start,
            stop,
            offset,
            both_sides,
            upright: true,
            solid: true,
            ..Attachment::default()
        };
        corridor.source.attachments = vec![
            along(
                "Bridge piers",
                [1.6, 12.0, 1.0],
                17.0,
                [0.0, -12.3],
                false,
                63.0,
                0.0,
            ),
            along(
                "Bridge rail",
                [0.14, 1.0, 1.9],
                2.0,
                [3.4, 0.1],
                true,
                34.0,
                0.0,
            ),
        ];
    }
    corridor
}

/// The valley's ground, and each corridor's own shape in it.
fn land() -> Result<(Heightfield, Vec<(Corridor, Track)>), String> {
    let mut laid = Vec::new();
    let mut out = Vec::new();
    for way in &WAYS {
        let mut corridor = corridor(way);
        let track = compile(&corridor.source, &Inputs::default())
            .map_err(|e| format!("{}: {e}", way.name))?
            .track;
        if way.preset == Preset::Road {
            // The bridge starts and ends where the road does its climbing.
            for (one, stop) in corridor.source.attachments.iter_mut().zip([24.0, 14.0]) {
                one.stop = (track.length() as f32 - 86.0 - stop).max(0.0);
            }
        }
        laid.push(ground::Laid::new(
            &track,
            &Placement::default(),
            &ground::beds(way.preset),
        ));
        out.push((corridor, track));
    }
    let shape = crate::terrain::Shape {
        size: [SIZE; 2],
        height: HEIGHT,
        side: SIDE,
    };
    let mut field = Heightfield::flat(SIDE, 0.0);
    for j in 0..SIDE {
        for i in 0..SIDE {
            let [x, z] = shape.local(i as f32, j as f32).map(f64::from);
            let rolling = 2.4 * (x / 31.0 + 0.6).sin() * (z / 27.0).cos()
                + 1.3 * ((x + 1.7 * z) / 17.0).sin();
            let rim = (((x * 0.82).hypot(z) - 78.0) / 50.0).clamp(0.0, 1.0);
            let height = 7.0 + rolling + 17.0 * rim * rim * (3.0 - 2.0 * rim);
            let index = field.index(i, j);
            field.samples[index] = ((height as f32 - FLOOR) / HEIGHT).clamp(0.0, 1.0);
        }
    }
    ground::shape(&mut field, &shape, &on_floor(), &laid);
    Ok((field, out))
}

fn on_floor() -> Placement {
    Placement {
        position: [0.0, FLOOR, 0.0],
        ..Placement::default()
    }
}

pub(super) fn files() -> Vec<(String, Vec<u8>)> {
    land()
        .and_then(|(field, _)| store::files(&store::Grid::from_heights(&field)))
        .unwrap_or_default()
}

/// An actor with a place and nothing else.
pub(super) fn bare(name: &str) -> Actor {
    let mut actor = Actor::new(name, cuboid("#FFFFFF", [1.0; 3]));
    actor.components.remove("Look");
    actor.components.remove("Body");
    actor
}

fn act(verb: &str, args: Vec<Value>) -> K {
    K::Verb {
        verb: verb.to_string(),
        args,
    }
}

pub(super) fn read(verb: &str, args: &[&str]) -> Value {
    let args = std::iter::once(verb).chain(args.iter().copied());
    op(
        Op::from_name(crate::verbs::OPERATOR),
        args.map(Value::text).collect(),
    )
}

fn set(name: &str, value: Value) -> K {
    K::SetVariable {
        name: name.to_string(),
        value,
    }
}

fn change(name: &str, by: f64) -> K {
    K::ChangeVariable {
        name: name.to_string(),
        value: num(by),
    }
}

fn ride(line: &str, metres: Value, lane: &str, up: f64) -> K {
    act(
        "place_on_corridor",
        vec![
            Value::text("myself"),
            Value::text(line),
            metres,
            Value::text(lane),
            num(up),
        ],
    )
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the corridor valley sample is 3D only".to_string());
    }
    let (field, ways) = land()?;
    let road = WAYS
        .iter()
        .position(|w| w.preset == Preset::Road)
        .map(|i| &ways[i].1)
        .ok_or("the valley lost its road")?;
    let spawn = measure::stood(road, &Placement::default())
        .at(6.0, Ends::Clamp)
        .ok_or("the road has no beginning")?
        .place
        .to_array();
    let road = road.length();
    let (mut project, library, player) = start(name, mode, PlayerPreset::ThirdPerson3d, |scene| {
        scene.actors.retain(|a| a.name != "Ground");
    })?;
    let scene = project.active_scene_mut();
    scene.world.background = "#A9C9E6".into();

    let mut land = bare("Valley");
    *land.components.placement_mut() = on_floor();
    let layer = |name: &str, color: &str, rules: LayerRules| TerrainLayer {
        name: name.into(),
        color: color.into(),
        rules,
        ..TerrainLayer::default()
    };
    land.components.insert(ActorComponent::Terrain {
        terrain: TerrainSpec {
            size: [SIZE; 2],
            height: HEIGHT,
            resolution: SIDE,
            heights: store::name_of(&store::Grid::from_heights(&field)),
            layers: vec![
                layer("Grass", "#6B8F47", LayerRules::default()),
                layer(
                    "Rock",
                    "#7C7469",
                    LayerRules {
                        enabled: true,
                        slope: [34.0, 90.0],
                        ..LayerRules::default()
                    },
                ),
            ],
            ..TerrainSpec::default()
        },
    });
    scene.add_actor(land);

    let mut ids = std::collections::BTreeMap::new();
    for (way, (corridor, _)) in WAYS.iter().zip(ways) {
        let mut actor = bare(way.name);
        actor.components.insert(ActorComponent::Corridor {
            corridor: Box::new(corridor),
        });
        let id = scene.add_actor(actor);
        scene.add_collider(&id, ColliderSpec::new(ColliderShape::Corridor), &library)?;
        ids.insert(way.name, id);
    }
    for way in &WAYS {
        let actor = scene
            .actor_mut(&ids[way.name])
            .ok_or("a corridor went missing")?;
        if let Some(corridor) = actor.components.corridor_mut() {
            for join in &mut corridor.joins {
                join.to = ids[join.to.as_str()].clone();
            }
        }
    }

    // Sixty ticks a second, so each step is a sixtieth of its speed.
    let step = |speed: f64| speed / 60.0;
    let mut cart = actor_at("Railcar", cuboid("#C2452D", [2.4, 0.5, 5.0]), [0.0; 3]);
    cart.graph.strands = vec![Arc::new(strand(
        0,
        vec![
            K::WhenStarted,
            K::Forever {
                body: body(vec![
                    change("rail metres", step(5.0)),
                    ride("Valley railway", var("rail metres"), "Track", 0.45),
                ]),
            },
        ],
    ))];
    place(scene, &library, cart, Some(BodyType::Kinematic), false)?;

    let mut van = actor_at("Van", cuboid("#E7B53C", [1.9, 1.7, 4.0]), [0.0; 3]);
    let there = num((road - 4.0).floor());
    van.graph.strands = vec![Arc::new(strand(
        0,
        vec![
            K::WhenStarted,
            K::Forever {
                body: body(vec![
                    K::While {
                        condition: op(Op::Lt, vec![var("van metres"), there.clone()]),
                        body: body(vec![
                            change("van metres", step(7.0)),
                            ride("Valley road", var("van metres"), "Right", 0.95),
                        ]),
                    },
                    set("van metres", num(4.0)),
                    K::While {
                        condition: op(Op::Lt, vec![var("van metres"), there]),
                        body: body(vec![
                            change("van metres", step(7.0)),
                            ride("Valley road", var("van metres"), "Left", 0.95),
                        ]),
                    },
                    set("van metres", num(4.0)),
                ]),
            },
        ],
    ))];
    place(scene, &library, van, Some(BodyType::Kinematic), false)?;

    let ball = actor_at(
        "Ball",
        Visual::Sphere {
            color: "#F4F1E6".into(),
            radius: 0.45,
        },
        [2.0, 12.6, 30.0],
    );
    place(scene, &library, ball, Some(BodyType::Dynamic), false)?;

    let station = actor_at(
        "Station",
        cuboid("#8C5A3C", [5.0, 3.0, 3.0]),
        [-41.0, 8.6, 65.5],
    );
    place(scene, &library, station, None, false)?;

    let player = scene.actor_mut(&player).ok_or("the player went missing")?;
    player.components.placement_mut().position =
        [spawn[0] as f32, spawn[1] as f32 + 1.4, spawn[2] as f32];
    let sign = "Way back";
    player.graph.push_strand(strand(
        640,
        vec![
            K::WhenStarted,
            K::ShowLabel {
                element: Value::text(sign),
                text: Value::text(""),
                anchor: UiAnchor::Top,
                x: num(0.0),
                y: num(20.0),
                width: num(520.0),
                height: num(44.0),
                parent: Value::text(""),
            },
            K::SetUiProp {
                prop: UiProp::Background,
                element: Value::text(sign),
                value: Value::text("#101725dc"),
            },
            K::Forever {
                body: body(vec![
                    K::SetUiProp {
                        prop: UiProp::Text,
                        element: Value::text(sign),
                        value: op(
                            Op::Join,
                            vec![
                                op(
                                    Op::Round,
                                    vec![read("corridor_route", &["metres", "myself", "Station"])],
                                ),
                                Value::text(" m by road and path to the station"),
                            ],
                        ),
                    },
                    K::Wait { duration: num(0.5) },
                ]),
            },
        ],
    ));
    for (name, value) in [("rail metres", 0.0), ("van metres", 20.0)] {
        super::super::genres::global(&mut project, name, value);
    }
    Ok(finish(project, library))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::corridor::kernel::Along;

    fn ground_at(field: &Heightfield, x: f64, z: f64) -> f64 {
        let at = |v: f64| ((v / f64::from(SIZE) + 0.5) * f64::from(SIDE - 1)).clamp(0.0, 255.999);
        let (u, v) = (at(x), at(z));
        let (i, j) = (u.floor() as u32, v.floor() as u32);
        let (s, t) = (u.fract(), v.fract());
        let h = |i, j| f64::from(field.at(i, j)) * f64::from(HEIGHT) + f64::from(FLOOR);
        (h(i, j) * (1.0 - s) + h(i + 1, j) * s) * (1.0 - t)
            + (h(i, j + 1) * (1.0 - s) + h(i + 1, j + 1) * s) * t
    }

    #[test]
    fn the_ground_lies_under_every_corridor() {
        let (field, ways) = land().unwrap();
        for (way, (_, track)) in WAYS.iter().zip(&ways) {
            let half = match way.preset {
                Preset::Road => 3.4,
                Preset::Rails => 1.4,
                Preset::River => 2.0,
                _ => 0.8,
            };
            let mut worst = (f64::NEG_INFINITY, 0.0, 0.0);
            let mut along = 0.0;
            while along <= track.length() {
                for right in [-half, 0.0, half] {
                    let at = measure::stood(track, &Placement::default())
                        .on(Along::Right(right), along, 0.0)
                        .unwrap()
                        .place;
                    let over = ground_at(&field, at.x, at.z) - at.y;
                    if over > worst.0 {
                        worst = (over, along, right);
                    }
                }
                along += 1.0;
            }
            println!("{} {:.1} m: {worst:?}", way.name, track.length());
            assert!(worst.0 < 0.0, "{} is buried: {worst:?}", way.name);
        }
    }

    #[test]
    fn the_ways_meet_where_they_say_they_do() {
        let (_, ways) = land().unwrap();
        let find = |name: &str| WAYS.iter().position(|w| w.name == name).unwrap();
        for (way, (_, track)) in WAYS.iter().zip(&ways) {
            for (end, to, at) in way.joins {
                let mine = if *end == JoinEnd::Start {
                    0.0
                } else {
                    track.length()
                };
                let mine = track.at(mine, Ends::Clamp).unwrap().place;
                let near = ways[find(to)].1.nearest(mine);
                let theirs = f64::from(*at).min(ways[find(to)].1.length());
                println!("{} to {to}: {near:?}", way.name);
                assert!((near.along - theirs).abs() < 1.5, "{near:?}");
                // Up to where the one it joins is wide enough to walk on to.
                assert!(near.distance < 3.2);
            }
        }
    }
}
