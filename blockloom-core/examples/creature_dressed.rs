//! A painted crawler, to look at in Studio, in Play and in an exported game.
//!
//! `new <painted foot> <folder>` makes a project whose creature wears the foot of another
//! project, such as `creature_kit/interop/marsh-shoe`, and a leg made for it.
//! `repaint <folder>` paints both anew and lets the family wear that. A saved game keeps
//! the look it was born with. In Play, E takes the near leg off and it grows back.
use blockloom_core::{
    blocks::{Instruction, InstructionKind as K, Strand},
    components::{ActorComponent, CameraAttach, CameraView},
    creature::{
        recipe::{KitRef, Wears},
        settle::settle,
        starters::{Starter, Stuff},
    },
    creature_kit::{
        Function,
        surface::{self, Book, SheetSlot},
    },
    living::spec::RuleChanges,
    pack::GamePack,
    physics::{ColliderShape, ColliderSpec},
    project::{self, Actor, Project},
    scene::{Mode, Visual},
    value::Value,
};
use std::{error::Error, fs, path::Path};

/// Bakes the sheet beside the project and answers what its editor would copy.
fn publish(book: &Book, dir: &Path) -> Result<KitRef, Box<dyn Error>> {
    let (game, rig) = book.lay_out("Mossback", None)?;
    book.bake(&game, &rig)?.write(book, dir)?;
    Ok(serde_json::from_slice(&fs::read(dir.join("looks.json"))?)?)
}

fn write(project: &Project, dir: &Path) -> Result<(), Box<dyn Error>> {
    project::save_project(project, dir)?;
    GamePack::new(project.clone()).write(&dir.join("game.pack"))?;
    Ok(())
}

fn meadow() -> Result<Project, Box<dyn Error>> {
    let mut project = Project::starter("Mossback", Mode::ThreeD);
    project.physics.stamp();
    let life = &mut project.living;
    life.clock.tick_millis = 250;
    life.clock.seed = 5;
    life.changes = RuleChanges::Adopt;
    settle(life, Starter::Crawler, "Mossback", &Stuff::default(), None)?;
    life.regions[0].spread = 0.;
    // Nobody eats or breeds here. A lost leg still grows back.
    life.rules
        .retain(|r| matches!(r.id.as_str(), "mossback_mend" | "rot"));
    let family = &mut life.creatures.as_mut().unwrap().families[0];
    family.starts[0].count = 1;
    family.starts[0].grown = 99;
    family.starts[0].varied = false;
    family.recipe.mind.moods.clear();

    let size = [24., 1., 24.];
    let mut floor = Actor::new(
        "Ground",
        Visual::Cuboid {
            color: "#57464b".into(),
            size,
        },
    );
    floor.components.placement_mut().position = [0., -0.5, 0.];
    floor.components.insert(ActorComponent::Collider {
        collider: ColliderSpec::new(ColliderShape::Box { size }),
    });
    let mut camera = Actor::blank("Player", Mode::ThreeD);
    camera.components.remove("Look");
    camera.components.placement_mut().position = [0., 0.32, 0.];
    camera.components.placement_mut().rotation[1] = 156.;
    camera.components.insert(ActorComponent::Camera {
        camera: CameraAttach {
            view: CameraView::ThirdPerson,
            distance: 2.42,
            pitch: 9.,
            offset: [0.; 3],
            fov: 39.,
        },
    });
    camera.graph.push_strand(Strand::with_instructions(
        0,
        0,
        vec![
            Instruction::new(K::WhenKeyPressed { key: "e".into() }),
            Instruction::new(K::Verb {
                verb: "living_hurt".into(),
                args: vec![
                    Value::text("mossback_1"),
                    Value::text("leg.0l"),
                    Value::number(99.),
                ],
            }),
        ],
    ));
    project.actors = vec![camera, floor];
    project.world.background = "#223449".into();
    project.world.lighting.illuminance = 4800.;
    project.world.lighting.ambient_brightness = 530.;
    project.world.post.exposure_ev = 9.3;
    Ok(project)
}

fn main() -> Result<(), Box<dyn Error>> {
    blockloom_core::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["new", foot, out] => {
            let out = Path::new(out);
            fs::create_dir(out)?;
            let mut project = meadow()?;
            let family = &mut project.living.creatures.as_mut().unwrap().families[0];
            let recipe = &mut family.recipe;
            let gene = recipe.gene("leg_length").unwrap();
            let long = recipe.genes[gene].value as u16;
            let mut book = surface::load(Path::new(foot))?;
            let foot = book.parts.keys().next().unwrap().clone();
            book.parts.get_mut(&foot).unwrap().right = true;
            // A part saved before sheets is a sheet of one, as in Studio.
            book.sheet.get_or_insert_with(|| {
                let one = SheetSlot {
                    name: "Foot".into(),
                    function: Function::Support,
                };
                [(foot.clone(), one)].into()
            });
            let slot = SheetSlot {
                name: "Leg".into(),
                function: Function::Limb,
            };
            let leg = book.add_slot(slot, [90, long, 90])?;
            book.parts.get_mut(&leg).unwrap().materials[0].base = [214, 150, 62];
            recipe.kit = Some(publish(&book, out)?);
            for part in &mut recipe.parts {
                let (slot, function) = match part.id.as_str() {
                    "leg" => (&leg, "Limb"),
                    "foot" => (&foot, "Support"),
                    _ => continue,
                };
                part.wears = Some(Wears {
                    slot: slot.clone(),
                    function: function.into(),
                });
            }
            write(&project, out)?;
        }
        ["repaint", dir] => {
            let dir = Path::new(dir);
            let mut project = project::read_project_dir(dir)?;
            let mut book = surface::load(dir)?;
            for surface in book.parts.values_mut() {
                surface.materials[0].base = [52, 112, 214];
            }
            let new = publish(&book, dir)?;
            let families = &mut project.living.creatures.as_mut().unwrap().families;
            println!("{:?} -> {}", families[0].recipe.kit, new.digest);
            families[0].recipe.kit = Some(new);
            write(&project, dir)?;
        }
        _ => {
            return Err(
                "Missing words: use new <painted foot> <folder>, or repaint <folder>".into(),
            );
        }
    }
    Ok(())
}
