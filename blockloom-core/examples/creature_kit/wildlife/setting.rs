//! Scenic art. The gate, load and shelf remain the actual game actors.
use super::*;
use blockloom_core::{
    creature_kit::{Function, surface::Surface},
    scene::Visual,
};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Stage {
    sketches: BTreeMap<String, Surface>,
    inlet: Vec<Plant>,
    pool: Vec<Plant>,
}

#[derive(Deserialize)]
struct Plant(String, [f32; 3], f32, f32, #[serde(default)] Option<String>);

pub(super) fn dress(game: &mut Project, profile: Profile, dir: &Path, source: &Path) -> Result<()> {
    let stage: Stage =
        serde_json::from_slice(&fs::read(source.with_file_name("shore.json")).map_err(|e| {
            format!("Missing shore ({e}): put shore.json beside the book or choose bare")
        })?)?;
    let flat = profile == Planar;
    let walk = profile == Blocks;
    let layout = if walk { stage.pool } else { stage.inlet };
    let mut palette = Project::starter("Shore", game.world.mode);
    palette.physics.stamp();
    palette.actors.clear();
    let mut rig = Rig {
        family: "shore".into(),
        motion: "static".into(),
        behavior: "inert".into(),
        profile,
        roles: Default::default(),
    };
    let mut book = Book::blank(&rig);
    for (key, art) in stage.sketches {
        if !layout.iter().any(|p| p.0 == key) {
            continue;
        }
        let mut a = Actor::blank(&key, palette.world.mode);
        let color = "#668855".to_owned();
        a.components.set_visual(if flat {
            Visual::Rect {
                size: [5.; 2],
                color,
            }
        } else {
            Visual::Cuboid {
                size: [0.05; 3],
                color,
            }
        });
        play::install(&mut palette, a.clone(), false)?;
        rig.bind(&key, Function::Body, None, a.id)?;
        book.parts.insert(key, art);
    }
    let baked = book.bake(&palette, &rig)?;
    fs::create_dir_all(dir.join("assets/creatures"))?;
    for (path, data) in &baked.assets {
        fs::write(dir.join(path), data)?;
    }
    for (i, Plant(kind, [x, y, z], angle, size, parent)) in layout.into_iter().enumerate() {
        let source = baked
            .project
            .actor(&rig.roles[&kind].actor)
            .unwrap()
            .visual()
            .unwrap();
        let mut prop = Actor::new(format!("Shore {kind} {i}"), source.clone());
        let position = if let Some(parent) = parent {
            let owner = game
                .actors
                .iter()
                .find(|a| a.name == parent)
                .ok_or_else(|| format!("Missing {parent}: restore the habitat actor"))?;
            prop.components.set_parent(&owner.id);
            let [a, b, c] = owner.placement().position;
            if flat {
                [a + x * 100., b + y * 100., c + 1. + z]
            } else {
                [a + x, b + y, c + z]
            }
        } else if flat {
            [112.5 + x * 100., y * 100., -30. + z]
        } else {
            [x, y, z]
        };
        let at = prop.components.placement_mut();
        at.position = position;
        at.rotation[2] = angle;
        at.scale = size;
        game.add_actor(prop);
    }
    game.world.background = if flat { "#1C4051" } else { "#163444" }.into();
    println!("{}", json!({"scenery":baked.metrics}));
    Ok(())
}
