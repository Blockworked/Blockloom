//! The Freight Well: a walked place on a small sphere, with weight, a lift, a
//! shuttle, stairs and crates to carry up.
//!
//! Floors here are flat in the space itself, and on a sphere those dip away
//! from their middles: a crate at the end of a long ledge means to slide.
//! What is up is the way straight off the lowest floor.

use super::super::MaterialLibrary;
use super::super::genres::{actor_at, cuboid, finish, global, num, op, start, strand, var};
use super::super::presets::PlayerPreset;
use super::drowned_observatory::{either, is, key, label, set, text, write};
use super::living::{act, read};
use super::surfaces::{PLATES, TILES, dressed};
use super::ways::{forever, scripts, wait};
use crate::blocks::{InstructionKind as K, Strand};
use crate::components::{ActorComponent, LightSpec};
use crate::curved::free::{Moves, PropSpec};
use crate::curved::kernel::volume::{Pose, V3, Volume};
use crate::curved::rooms::Room;
use crate::curved::setup::Finish;
use crate::curved::space::place_for;
use crate::curved::{Curve, Fills, Geometry};
use crate::physics::ColliderSpec;
use crate::project::{Actor, Project, Scene};
use crate::scene::{Mode, Placement};
use crate::ui::UiAnchor;
use crate::value::{Op, Value};

/// How high the lift and the shuttle go between.
const DECK: f64 = 4.9;
/// The plates, each a storey over the last, and where they lie.
pub const PLATES_AT: [(&str, V3); 3] = [
    ("Low plate", [-4.2, 0.03, 4.0]),
    ("Middle plate", [2.4, 5.03, -4.4]),
    ("High plate", [-4.4, 7.03, 4.5]),
];
pub const CRATES: [(&str, V3); 3] = [
    ("Crate one", [1.2, 0.32, 1.6]),
    ("Crate two", [0.0, 0.32, 2.6]),
    ("Crate three", [2.4, 0.32, 2.8]),
];

/// A spot `x` and `z` along the lowest floor and `y` straight up from there,
/// standing upright.
pub fn level(space: &Volume, [x, y, z]: V3) -> Pose {
    space.travel(&space.go([x, 0.0, z]), [0.0, y, 0.0])
}

struct Yard<'a> {
    scene: &'a mut Scene,
    library: &'a MaterialLibrary,
    space: Volume,
}

impl Yard<'_> {
    fn stand(&self, at: V3, mut actor: Actor) -> Actor {
        actor.components.remove("Body");
        *actor.components.placement_mut() =
            place_for(&self.space, &level(&self.space, at), &Placement::default());
        actor
    }

    fn slab(
        &mut self,
        name: &str,
        color: &str,
        at: V3,
        size: V3,
        more: Vec<ActorComponent>,
        strands: Vec<Strand>,
    ) -> Result<(), String> {
        let mut actor = self.stand(
            at,
            actor_at(name, cuboid(color, size.map(|v| v as f32)), [0.0; 3]),
        );
        for part in more {
            actor.components.insert(part);
        }
        scripts(&mut actor, strands);
        let id = self.scene.add_actor(actor);
        self.scene
            .add_collider(&id, ColliderSpec::from_look(), self.library)?;
        Ok(())
    }

    fn lamp(&mut self, at: V3, color: &str, lumens: f32) {
        let mut lamp = self.stand(at, actor_at("Lamp", cuboid(color, [0.1; 3]), [0.0; 3]));
        lamp.components.remove("Look");
        lamp.components.insert(ActorComponent::Light {
            light: LightSpec {
                color: color.into(),
                intensity: lumens,
                range: 16.0,
                shadows: true,
                ..LightSpec::default()
            },
        });
        self.scene.add_actor(lamp);
    }

    /// Lights up while a crate lies on it.
    fn plate(&mut self, name: &str, at: V3) {
        let lit = name.to_lowercase();
        let on = (CRATES.iter())
            .map(|(crate_, _)| op(Op::Lt, vec![read("space_distance", &[crate_]), num(0.75)]))
            .reduce(|a, b| op(Op::Or, vec![a, b]))
            .unwrap_or_else(|| num(0.0));
        let color = |to: &str| K::SetColor {
            color: Value::text(to),
        };
        let mut plate = self.stand(
            at,
            actor_at(name, cuboid("#5A4B3C", [1.1, 0.05, 1.1]), [0.0; 3]),
        );
        scripts(
            &mut plate,
            vec![strand(
                0,
                vec![
                    K::WhenSceneStarts,
                    forever(vec![
                        either(
                            on,
                            vec![set(&lit, num(1.0)), color("#FFD166")],
                            vec![set(&lit, num(0.0)), color("#5A4B3C")],
                        ),
                        wait(0.1),
                    ]),
                ],
            )],
        );
        self.scene.add_actor(plate);
    }
}

/// To and fro for ever, with time to step on at either end.
fn to_and_fro(by: V3, seconds: f64) -> Vec<Strand> {
    let go = |sign: f64| {
        let [right, up, ahead] = by.map(|v| num(v * sign));
        act("space_go", vec![right, up, ahead, num(seconds)])
    };
    vec![strand(
        0,
        vec![
            K::WhenSceneStarts,
            forever(vec![
                wait(3.0),
                go(1.0),
                wait(seconds + 3.0),
                go(-1.0),
                wait(seconds),
            ]),
        ],
    )]
}

const STORY: &str = "The Freight Well\nA small sphere, and weight. Put a crate on each of the three plates: on the floor, on the ledge and on the balcony.\nA lift goes up the back, a shuttle goes across. Long floors dip at their ends here.";
const KEYS: &str =
    "WASD walk, mouse look, Space jump, Shift run, E take or put down, F throw, R start over";

fn keeper() -> Vec<Strand> {
    let full = || op(Op::Neq, vec![read("space_held", &[]), Value::text("")]);
    let mut hud = vec![K::WhenSceneStarts];
    hud.extend(label("story", UiAnchor::TopLeft, 16.0, 16.0, 480.0, 146.0));
    hud.push(write("story", Value::text(STORY)));
    hud.extend(label("tally", UiAnchor::TopRight, -16.0, 16.0, 220.0, 44.0));
    hud.extend(label("news", UiAnchor::Bottom, 0.0, -66.0, 620.0, 42.0));
    hud.push(write(
        "news",
        Value::text("Look at a crate and press E to take it."),
    ));
    hud.extend(label("keys", UiAnchor::Bottom, 0.0, -16.0, 900.0, 42.0));
    hud.push(write("keys", Value::text(KEYS)));
    let lit = || {
        (PLATES_AT.iter())
            .map(|(name, _)| var(&name.to_lowercase()))
            .reduce(|a, b| op(Op::Add, vec![a, b]))
            .unwrap_or_else(|| num(0.0))
    };
    hud.push(forever(vec![
        write(
            "tally",
            text(vec![
                Value::text("Plates lit: "),
                lit(),
                Value::text(" of 3"),
            ]),
        ),
        either(
            op(
                Op::And,
                vec![op(Op::Gt, vec![lit(), num(2.5)]), is("balanced", num(0.0))],
            ),
            vec![
                set("balanced", num(1.0)),
                write(
                    "news",
                    Value::text("All three plates are down. The well is in balance."),
                ),
            ],
            vec![],
        ),
        wait(0.1),
    ]));
    vec![
        strand(0, hud),
        key(
            0,
            "e",
            vec![either(
                full(),
                vec![act("space_drop", vec![])],
                vec![
                    act("space_grab", vec![]),
                    wait(0.1),
                    either(
                        full(),
                        vec![write("news", Value::text("Heavy, but it will go."))],
                        vec![write(
                            "news",
                            Value::text("Nothing in reach. Look right at a crate."),
                        )],
                    ),
                ],
            )],
        ),
        key(0, "f", vec![act("space_throw", vec![num(4.0)])]),
        key(
            0,
            "r",
            vec![
                act("space_start_over", vec![]),
                set("balanced", num(0.0)),
                write("news", Value::text("Everything is back where it was.")),
            ],
        ),
    ]
}

fn fill(scene: &mut Scene, library: &MaterialLibrary) -> Result<(), String> {
    let space = scene.world.geometry.volume();
    let world = &mut scene.world;
    world.background = "#1B1420".into();
    world.fog.height.enabled = true;
    (world.fog.height.distance, world.fog.height.falloff) = (120.0, 0.0);
    world.lighting.ambient_color = "#C9B8D8".into();
    world.lighting.ambient_brightness = 380.0;
    world.lighting.illuminance = 0.0;
    // Its floor is the sheet that up is measured from.
    let well = Room::new(level(&space, [0.0, 6.5, 0.0]), [12.0, 13.0, 12.0], 0.4);
    let brick = Finish {
        color: "#B98E74".into(),
        material: Some(dressed(TILES, 0.8, 0.0)),
        lamp: 0.0,
    };
    scene.add_room("Well", &well, &brick, library)?;
    let mut yard = Yard {
        scene,
        library,
        space,
    };
    let iron = || ActorComponent::Material {
        material: dressed(PLATES, 0.4, 0.5),
        source: None,
    };
    yard.slab(
        "Back ledge",
        "#8FA0B3",
        [0.0, 4.85, -4.4],
        [11.6, 0.3, 3.0],
        vec![iron()],
        vec![],
    )?;
    yard.slab(
        "Front ledge",
        "#8FA0B3",
        [0.0, 4.85, 4.6],
        [11.6, 0.3, 2.6],
        vec![iron()],
        vec![],
    )?;
    for step in 1..=8 {
        let high = 0.25 * f64::from(step);
        yard.slab(
            &format!("Stair {step}"),
            "#A7B4C2",
            [2.0 - 0.5 * f64::from(step), 5.0 + high * 0.5, 4.6],
            [0.5, high, 2.5],
            vec![iron()],
            vec![],
        )?;
    }
    yard.slab(
        "Balcony",
        "#8FA0B3",
        [-4.0, 6.85, 4.6],
        [3.6, 0.3, 2.6],
        vec![iron()],
        vec![],
    )?;
    yard.slab(
        "Lift",
        "#E0A030",
        [-3.6, 0.12, -1.4],
        [2.4, 0.2, 2.4],
        vec![iron()],
        to_and_fro([0.0, DECK - 0.12, 0.0], 4.0),
    )?;
    yard.slab(
        "Shuttle",
        "#3FA7A0",
        [3.6, DECK, -1.75],
        [2.4, 0.2, 2.0],
        vec![iron()],
        to_and_fro([0.0, 0.0, -4.0], 4.0),
    )?;
    for (name, at) in PLATES_AT {
        yard.plate(name, at);
    }
    for (name, at) in CRATES {
        let prop = PropSpec {
            carried: true,
            reach: 2.6,
            hold: 1.25,
            steady: false,
            mass: 14.0,
            falls: true,
            drag: 0.05,
            spin_drag: 0.6,
            bounce: 0.1,
            friction: 0.8,
        };
        yard.slab(
            name,
            "#C58B4B",
            at,
            [0.6; 3],
            vec![ActorComponent::SpaceProp { prop }],
            vec![],
        )?;
    }
    for (at, color) in [
        ([-3.0, 3.6, 2.0], "#FFD9A0"),
        ([3.0, 3.6, 0.0], "#FFD9A0"),
        ([0.0, 8.6, -3.0], "#CFE0FF"),
        ([0.0, 9.6, 3.0], "#CFE0FF"),
    ] {
        yard.lamp(at, color, 150_000.0);
    }
    let player = (scene.actors.iter_mut())
        .find(|a| a.components.space_mover().is_some())
        .ok_or("the keeper went missing")?;
    scripts(player, keeper());
    *player.components.placement_mut() = place_for(
        &space,
        &level(&space, [4.0, 0.87, 4.2]),
        &Placement::default(),
    );
    Ok(())
}

pub(super) fn build(name: &str, mode: Mode) -> Result<Project, String> {
    if !mode.is_3d() {
        return Err("the freight well template is 3D only".into());
    }
    let (mut project, _, _) = start(name, mode, PlayerPreset::FirstPerson3d, |scene| {
        scene.actors.retain(|a| a.name == "Player");
    })?;
    for (plate, _) in PLATES_AT {
        global(&mut project, &plate.to_lowercase(), 0.0);
    }
    global(&mut project, "balanced", 0.0);
    let id = project.active_scene().id.clone();
    project.rename_scene(&id, "Freight Well")?;
    let geometry = Geometry {
        curve: Curve::Spherical,
        fills: Fills::Space,
        radius: 11.0,
        edge: 16.0,
        sight: 34.0,
        remembers: true,
    };
    project.open_space(&id, geometry, Moves::Walk)?;
    let library = project.physics.materials.clone();
    fill(project.active_scene_mut(), &library)?;
    Ok(finish(project, library))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stands_in_its_space_with_level_floors() {
        let project = build("Freight Well", Mode::ThreeD).unwrap();
        let found = crate::curved::check::problems(&project);
        let said: Vec<_> = found.iter().map(|p| p.message.clone()).collect();
        assert!(said.is_empty(), "{said:#?}");
        let space = project.active_scene().world.geometry.volume();
        for (_, at) in PLATES_AT {
            let pose = level(&space, at);
            assert!((space.height(pose.at()) - at[1]).abs() < 1e-9);
            assert!((space.up(&pose).unwrap()[1] - 1.0).abs() < 1e-9);
        }
        // The ledge's end is lower than its middle, as on any sphere.
        let ledge = level(&space, [0.0, 5.0, -4.4]);
        let end = space.travel(&ledge, [5.5, 0.0, 0.0]);
        assert!(space.height(end.at()) < 4.6, "{}", space.height(end.at()));
    }
}
