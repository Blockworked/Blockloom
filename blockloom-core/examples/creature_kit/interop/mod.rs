//! Publish a single ordinary actor for a consumer that supplies its own collision.
use super::{Result, history};
use blockloom_core::{
    creature_kit::{
        Function,
        surface::{self, Book},
    },
    pack::GamePack,
};
use std::{fs, path::Path};

pub fn part(source: &Path, dir: &Path) -> Result<()> {
    let book: Book = serde_json::from_slice(&fs::read(source)?)?;
    let (project, rig) = book.standalone("Studied sole", Function::Support)?;
    let output = book.bake(&project, &rig)?;
    fs::create_dir(dir)?;
    output.write(&book, dir)?;
    surface::verify(dir, &output.project, &rig, &book)?;
    fs::write(dir.join("recipe.json"), serde_json::to_vec_pretty(&book)?)?;
    GamePack::new(output.project).write(&dir.join("game.pack"))?;
    history::seal(dir, None, &serde_json::to_string_pretty(&rig)?)?;
    Ok(())
}
