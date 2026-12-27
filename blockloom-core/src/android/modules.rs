//! Scripts in a sealed Android game. Both ABIs use the same sandbox modules.
use crate::{project::Project, script, script::lang::Language};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct Modules<'a> {
    pub native: Vec<&'a str>,
    pub wasm: BTreeMap<PathBuf, &'a str>,
}

impl<'a> Modules<'a> {
    pub fn plan(project: &'a Project) -> Result<Self, String> {
        crate::systems::validate(project).map_err(|problems| problems.join("\n"))?;
        let actors = project
            .scenes
            .iter()
            .flat_map(|s| &s.actors)
            .flat_map(|actor| actor.components.scripts())
            .map(|path| (path, false));
        let systems = crate::systems::script_paths(project)
            .into_iter()
            .map(|path| (path, true));
        let root = Path::new("");
        let mut native = BTreeMap::new();
        let mut wasm = BTreeMap::new();
        for (path, system) in actors.chain(systems) {
            if !script::is_script_entry(path)
                || path.contains(':')
                || path
                    .split(['/', '\\'])
                    .any(|part| part.starts_with('.') || part.is_empty())
            {
                return Err(format!(
                    "Invalid Android script path {path}: use a script under assets/scripts"
                ));
            }
            let (files, key) = match Language::of(path).unwrap() {
                Language::Rust if !system => {
                    (&mut native, PathBuf::from(script::crate_name_of(path)))
                }
                Language::Rust => (
                    &mut wasm,
                    script::library_path_for(root, path, Some(script::WEB_TARGET)),
                ),
                Language::C => (&mut wasm, script::lang::guest_wasm_path(root, path)),
                Language::Prebuilt => (&mut wasm, script::source_path(root, path)),
                language => {
                    return Err(format!(
                        "{path} is a {} script that needs a component host: use Rust, C or a core WebAssembly module for Android",
                        language.name()
                    ));
                }
            };
            if let Some(other) = files.insert(key, path)
                && other != path
            {
                return Err(format!(
                    "{other} and {path} build to the same Android module: rename one of them"
                ));
            }
        }
        Ok(Self {
            native: native.into_values().collect(),
            wasm,
        })
    }

    pub fn check_wasm(
        &self,
        dir: &Path,
        mut check: impl FnMut(&[u8], &str) -> Result<(), String>,
    ) -> Result<(), String> {
        for (file, source) in &self.wasm {
            crate::build_control::check()?;
            let bytes = std::fs::read(dir.join(file)).map_err(|error| {
                format!("Cannot read the Android module for {source} ({error}): rebuild it as core WebAssembly")
            })?;
            if !bytes.starts_with(b"\0asm\x01\0\0\0") {
                return Err(format!(
                    "{source} is not core WebAssembly: build a Blockloom core module for Android"
                ));
            }
            check(&bytes, source)?;
        }
        Ok(())
    }

    pub(crate) fn stage(&self, dir: &Path, game: &Path) -> Result<usize, String> {
        // Prebuilt scripts are already in the copied assets tree.
        for file in self
            .wasm
            .keys()
            .filter(|p| p.starts_with(script::BUILD_DIR))
        {
            let out = game.join(file);
            std::fs::create_dir_all(out.parent().unwrap())
                .and_then(|()| std::fs::copy(dir.join(file), &out))
                .map_err(|e| {
                    format!("Cannot stage {} ({e}): rebuild the script", file.display())
                })?;
        }
        self.check_wasm(game, |_, _| Ok(()))?;
        Ok(self.native.len() + self.wasm.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{components::ActorComponent, project::Actor, scene::Mode, systems::GameSystem};

    #[test]
    fn the_same_c_module_can_drive_an_actor_and_a_game_system() {
        let mut project = Project::starter("Test", Mode::ThreeD);
        let path = "assets/scripts/round.c";
        let mut rules = Actor::blank("Rules", Mode::ThreeD);
        rules
            .components
            .insert(ActorComponent::Script { path: path.into() });
        project.scenes[0].actors.push(rules);
        project.systems.push(GameSystem::new("round", path));
        let plan = Modules::plan(&project).unwrap();
        assert!(plan.native.is_empty());
        assert_eq!(plan.wasm.len(), 1);
        assert_eq!(
            plan.wasm[Path::new(".blockloom/build/guest/round.wasm")],
            path
        );

        project.systems[0].path = "assets/scripts/other/round.c".into();
        assert!(
            Modules::plan(&project)
                .err()
                .unwrap()
                .contains("rename one")
        );
        project.systems[0].enabled = false;
        assert!(Modules::plan(&project).is_ok());
    }
}
