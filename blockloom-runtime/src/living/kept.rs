//! Where this platform keeps a living world: a folder beside the save, or
//! the browser's storage. A world with no save to belong to (a test's)
//! lives in memory.

use crate::engine::Engine;
use blockloom_core::living::World;
use blockloom_core::living::provider::Providers;
use blockloom_core::living::store::Opened;
use blockloom_core::living::world::Logged;

#[cfg(not(target_arch = "wasm32"))]
pub(super) use native::Kept;
#[cfg(target_arch = "wasm32")]
pub(super) use web::Kept;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use blockloom_core::living::store::{self, Keeper, Store};
    use std::path::PathBuf;

    pub(crate) struct Kept(Option<Folder>);

    struct Folder {
        dir: PathBuf,
        keeper: Keeper,
    }

    impl Kept {
        pub fn open(
            engine: &Engine,
            providers: &Providers,
            fresh: bool,
        ) -> Result<(Self, Option<Opened>), String> {
            if engine.save_path.as_os_str().is_empty() {
                return Ok((Self(None), None));
            }
            let dir = store::dir_for(&engine.save_path);
            if fresh && store::exists(&dir) {
                // The creator or the player asked for it, and it still
                // isn't thrown away.
                clear_aside(&dir);
                store::set_aside(&dir).map_err(|e| e.to_string())?;
            }
            let (store, opened) = Store::open(&dir, providers).map_err(|e| e.to_string())?;
            let keeper = Keeper::new(store).map_err(|e| e.to_string())?;
            Ok((Self(Some(Folder { dir, keeper })), opened))
        }

        /// Adds to the journal.
        pub fn note(&mut self, lines: Vec<Logged>, world: &mut World) {
            let Some(folder) = &mut self.0 else {
                return;
            };
            if !folder.dir.join("lock").exists() {
                // The save was deleted under the run: it begins again here.
                self.copy(lines, world);
                return;
            }
            folder.keeper.append(lines);
        }

        pub fn copy(&mut self, lines: Vec<Logged>, world: &mut World) {
            let Some(folder) = &mut self.0 else {
                return;
            };
            if !folder.dir.join("lock").exists()
                && let Ok((store, _)) = Store::open(&folder.dir, &Providers::default())
                && let Ok(keeper) = Keeper::new(store)
            {
                folder.keeper = keeper;
            }
            folder.keeper.keep(lines, world.save());
        }

        pub fn lines(&self) -> u64 {
            self.0.as_ref().map_or(0, |folder| folder.keeper.lines())
        }

        pub fn trouble(&self) -> String {
            self.0
                .as_ref()
                .and_then(|folder| folder.keeper.trouble())
                .map(|trouble| trouble.to_string())
                .unwrap_or_default()
        }

        /// Waits for the disk to have it all.
        pub fn finish(self) -> Result<(), String> {
            self.0.map_or(Ok(()), |folder| {
                folder.keeper.finish().map_err(|e| e.to_string())
            })
        }
    }

    /// Keeps only the last few worlds that were started over.
    fn clear_aside(dir: &std::path::Path) {
        const LAST: usize = 3;
        let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        let aside = |n: usize| dir.with_file_name(format!("{name}.aside-{n}"));
        if (1..=LAST).all(|n| aside(n).exists()) {
            let _ = std::fs::remove_dir_all(aside(1));
            for n in 2..=LAST {
                let _ = std::fs::rename(aside(n), aside(n - 1));
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use blockloom_core::living::store;

    /// Browser storage is small and slow to write, so there is only the
    /// whole copy, written less often.
    pub(crate) struct Kept {
        project: String,
        branch: Option<String>,
        slot: String,
        lines: u64,
        trouble: String,
    }

    impl Kept {
        pub fn open(
            engine: &Engine,
            providers: &Providers,
            fresh: bool,
        ) -> Result<(Self, Option<Opened>), String> {
            let kept = Self {
                project: engine.project.id.clone(),
                branch: engine.save_branch.clone(),
                slot: engine.save_slot.clone(),
                lines: 0,
                trouble: String::new(),
            };
            if fresh {
                return Ok((kept, None));
            }
            // Storage that is off means a world for this visit only, which
            // the first copy will say.
            let found =
                crate::web::load_living_in(&kept.project, kept.branch.as_deref(), &kept.slot)
                    .unwrap_or_default();
            let opened = found
                .map(|text| {
                    store::copy_from_text(&text)
                        .and_then(|saved| World::open(saved, providers))
                        .map(|world| Opened {
                            world,
                            repaired: None,
                        })
                        .map_err(|why| store::Trouble::Broken(why).to_string())
                })
                .transpose()?;
            Ok((kept, opened))
        }

        /// Lines worth a copy: every few seconds one is made of them.
        pub fn note(&mut self, lines: Vec<Logged>, world: &mut World) {
            self.lines += lines.len() as u64;
            let asked = lines
                .iter()
                .any(|line| matches!(line, Logged::Command { .. }));
            if asked || self.lines >= 6 {
                self.copy(Vec::new(), world);
            }
        }

        pub fn copy(&mut self, _: Vec<Logged>, world: &mut World) {
            self.lines = 0;
            let written = store::copy_text(&world.save())
                .map_err(|e| e.to_string())
                .and_then(|text| {
                    crate::web::store_living_in(
                        &self.project,
                        self.branch.as_deref(),
                        &self.slot,
                        &text,
                    )
                });
            self.trouble = written
                .err()
                .map(|why| format!("The living world can't be saved: {why}"))
                .unwrap_or_default();
        }

        pub fn lines(&self) -> u64 {
            self.lines
        }

        pub fn trouble(&self) -> String {
            self.trouble.clone()
        }

        pub fn finish(self) -> Result<(), String> {
            Ok(())
        }
    }
}
