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
    use blockloom_core::living::spec::SavePolicy;
    use blockloom_core::living::store::{self, Keeper, Store};
    use std::path::PathBuf;

    /// Journal lines after which a whole new copy is due.
    const LINES: u64 = 4000;
    /// Count the encoded size too, since a single command can carry a long script.
    const REPAIR_BYTES: usize = 2 * 1024 * 1024;

    pub(crate) struct Kept(Option<Folder>);

    struct Folder {
        dir: PathBuf,
        keeper: Keeper,
        repair: Option<Repair>,
    }

    /// Between explicit saves nothing may be added to the last journal on disk.
    #[derive(Default)]
    struct Repair {
        lines: Vec<Logged>,
        bytes: usize,
        independent: bool,
    }

    impl Repair {
        fn hold(&mut self, more: Vec<Logged>) {
            if self.independent || more.is_empty() {
                return;
            }
            if self.lines.len().saturating_add(more.len()) <= LINES as usize
                && let Ok(batch) = serde_json::to_vec(&more)
                && batch.len() <= REPAIR_BYTES - self.bytes
            {
                self.bytes += batch.len();
                self.lines.extend(more);
            } else {
                self.independent = true;
                self.lines = Vec::new();
            }
        }
    }

    impl Kept {
        /// `fresh` begins a new world. The one there stays where it is until
        /// the new one is first kept.
        pub fn open(
            engine: &Engine,
            providers: &Providers,
            fresh: bool,
        ) -> Result<(Self, Option<Opened>), String> {
            if engine.save_path.as_os_str().is_empty() {
                return Ok((Self(None), None));
            }
            let dir = store::dir_for(&engine.save_path);
            let (store, opened) = if fresh {
                Store::start_over(&dir).map(|store| (store, None))
            } else {
                Store::open(&dir, providers)
            }
            .map_err(|e| e.to_string())?;
            let keeper = Keeper::new(store).map_err(|e| e.to_string())?;
            let spec = &engine.project.living;
            let repair = (spec.saves == SavePolicy::Asked
                && spec
                    .materials
                    .as_ref()
                    .is_some_and(|f| f.checkpoint_plugin.is_empty()))
            .then(|| Repair {
                independent: opened.is_none(),
                ..Default::default()
            });
            Ok((
                Self(Some(Folder {
                    dir,
                    keeper,
                    repair,
                })),
                opened,
            ))
        }

        pub fn hold(&mut self, lines: Vec<Logged>) {
            if let Some(repair) = self.0.as_mut().and_then(|folder| folder.repair.as_mut()) {
                repair.hold(lines);
            }
        }

        #[cfg(feature = "plugins")]
        pub(crate) fn shared(
            &mut self,
            saved: blockloom_core::living::world::Saved,
        ) -> Result<u64, String> {
            let folder = self
                .0
                .as_mut()
                .ok_or("No disk save in this run: use a local Play slot")?;
            if folder.keeper.busy() {
                return Err("The previous save is busy: wait for its disk receipt".into());
            }
            Ok(folder.keeper.keep_independent(saved))
        }

        #[cfg(feature = "plugins")]
        pub(crate) fn written(&self) -> u64 {
            self.0.as_ref().map_or(0, |f| f.keeper.written())
        }

        /// Adds to the journal.
        pub fn note(&mut self, lines: Vec<Logged>) {
            if let Some(folder) = &mut self.0 {
                folder.keeper.append(lines);
            }
        }

        pub fn copy(&mut self, lines: Vec<Logged>, world: &mut World) {
            if let Some(folder) = &mut self.0 {
                let lines = if let Some(repair) = &mut folder.repair {
                    repair.hold(lines);
                    let history = std::mem::take(repair);
                    if history.independent {
                        folder.keeper.keep_independent(world.save());
                        return;
                    }
                    history.lines
                } else {
                    lines
                };
                folder.keeper.keep(lines, world.save());
            }
        }

        /// The disk is still busy with what it was given.
        pub fn busy(&self) -> bool {
            self.0.as_ref().is_some_and(|folder| folder.keeper.busy())
        }

        /// The journal is long enough for a whole copy, unless one is on
        /// its way.
        pub fn full(&self) -> bool {
            self.0
                .as_ref()
                .is_some_and(|folder| folder.keeper.lines() >= LINES && !folder.keeper.copying())
        }

        /// Nothing more can be noted until a whole copy is kept.
        pub fn needs_copy(&self) -> bool {
            self.0.as_ref().is_some_and(|folder| {
                folder.keeper.needs_copy()
                    // The save was deleted under the run: it begins again here.
                    || !folder.keeper.busy() && !folder.dir.exists()
            })
        }

        /// Something was noted since the last copy.
        pub fn noted(&self) -> bool {
            self.0
                .as_ref()
                .is_some_and(|folder| folder.keeper.lines() > 0)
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
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::*;
    use blockloom_core::living::shelf::TextStore;
    use blockloom_core::living::store::Trouble;

    pub(crate) struct Kept {
        store: TextStore<crate::web::LivingShelf>,
        trouble: Option<Trouble>,
        noted: bool,
    }

    impl Kept {
        pub fn open(
            engine: &Engine,
            providers: &Providers,
            fresh: bool,
        ) -> Result<(Self, Option<Opened>), String> {
            let save = crate::web::save_name(
                &engine.project.id,
                engine.save_branch.as_deref(),
                &engine.save_slot,
            )?;
            let owner = blockloom_core::living::shelf::somebody();
            let shelf = crate::web::LivingShelf;
            let (store, opened) = if fresh {
                (TextStore::start_over(shelf, &save, &owner), None)
            } else {
                TextStore::open(shelf, &save, &owner, providers).map_err(|e| e.to_string())?
            };
            let kept = Self {
                store,
                trouble: None,
                noted: false,
            };
            Ok((kept, opened))
        }

        pub fn note(&mut self, lines: Vec<Logged>) {
            self.noted = true;
            if !self.store.needs_copy() {
                self.trouble = self.store.append(&lines).err();
            }
        }

        pub fn copy(&mut self, _: Vec<Logged>, world: &mut World) {
            self.trouble = self.store.keep(&world.save()).err();
            self.noted = self.trouble.is_some();
        }

        pub fn busy(&self) -> bool {
            false
        }

        pub fn full(&self) -> bool {
            self.store.full()
        }

        /// A world another tab took is not this one's to write any more.
        pub fn needs_copy(&self) -> bool {
            let unsaved = crate::web::unsaved_living().is_some();
            self.trouble != Some(Trouble::Elsewhere) && (self.store.needs_copy() || unsaved)
        }

        pub fn noted(&self) -> bool {
            self.noted
        }

        pub fn trouble(&self) -> String {
            // What the page couldn't keep for its worker comes back later.
            self.trouble
                .as_ref()
                .map(ToString::to_string)
                .or_else(crate::web::unsaved_living)
                .unwrap_or_default()
        }

        pub fn finish(self) -> Result<(), String> {
            self.trouble.map_or(Ok(()), |why| Err(why.to_string()))
        }
    }
}
