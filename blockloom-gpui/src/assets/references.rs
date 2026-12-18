//! Read-only mode keeps draggable asset rows beside modal and docked forms.
use super::{AssetEntry, AssetKind, Assets, Drag, Kit, tool};
use blockloom_core::assets;
use gpui::{prelude::*, *};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

pub(crate) const WIDTH: f64 = 210.;

pub(crate) fn accepts(kind: &str, path: &str) -> bool {
    if path.is_empty() || assets::normalize(path).as_deref() != Some(path) {
        return false;
    }
    match kind {
        "" | "any" => true,
        "sound" => assets::kind_of(path) == AssetKind::Audio,
        kind => match serde_json::from_value::<AssetKind>(kind.into()) {
            Ok(ty) => ty != AssetKind::Folder && assets::kind_of(path) == ty,
            // Plugins can also declare an extension, e.g. a voxel .blockworld.
            Err(_) => path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case(kind)),
        },
    }
}

pub(crate) fn files(root: &Path, kind: &str) -> Result<Vec<AssetEntry>, String> {
    if root.as_os_str().is_empty() {
        return Err("Open a saved project to browse files.".into());
    }
    let mut files = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        for entry in assets::list(root, &folder)? {
            let path = root.join(&entry.path);
            if entry.protected || path.is_symlink() {
                continue;
            }
            if entry.kind == AssetKind::Folder {
                folders.push(entry.path);
            } else if accepts(kind, &entry.path) && path.is_file() {
                files.push(entry);
            }
        }
    }
    files.sort_by_cached_key(|s| s.path.to_lowercase());
    Ok(files)
}

#[derive(Default)]
pub(super) struct Index {
    entries: Vec<(String, AssetEntry)>,
    loading: Option<Task<()>>,
}

impl Assets {
    pub(crate) fn references(
        kit: Rc<Kit>,
        root: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self::new(kit, root, window, cx);
        view.references = Some(Index::default());
        view.search
            .update(cx, |search, _| search.size = Some((WIDTH - 48., 27.)));
        view.load_references(cx);
        view
    }

    fn load_references(&mut self, cx: &mut Context<Self>) {
        self.clear_listing(cx);
        self.error = None;
        self.selected.clear();
        let root = self.thumbnails.root().to_owned();
        let job = cx.background_executor().spawn(async move {
            files(&root, "any").map(|entries| {
                entries
                    .into_iter()
                    .map(|entry| (entry.path.to_lowercase(), entry))
                    .collect()
            })
        });
        let index = self.references.as_mut().unwrap();
        index.entries.clear();
        index.loading = Some(cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |this, cx| {
                let index = this.references.as_mut().unwrap();
                index.loading = None;
                match result {
                    Ok(rows) => index.entries = rows,
                    Err(error) => this.error = Some(error),
                }
                this.filter_references(cx);
            });
        }));
        cx.notify();
    }

    pub(super) fn filter_references(&mut self, cx: &mut Context<Self>) {
        self.clear_listing(cx);
        self.selected.clear();
        let query = self.query.trim().to_lowercase();
        let index = self.references.as_ref().unwrap();
        self.entries = index
            .entries
            .iter()
            .filter(|(path, _)| path.contains(&query))
            .map(|(_, entry)| entry.clone())
            .collect();
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    pub(super) fn reference_view(&self, body: Div, cx: &Context<Self>) -> Stateful<Div> {
        let kit = &self.kit;
        let loading = self.references.as_ref().unwrap().loading.is_some();
        div()
            .id("reference-assets")
            .flex_none()
            .h_full()
            .w(px(WIDTH as f32))
            .overflow_hidden()
            .flex()
            .flex_col()
            .text_size(px(12.))
            .border_r_1()
            .border_color(kit.c("borderSoft"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_none()
                    .h(px(32.))
                    .child(self.search.clone())
                    .child(
                        tool(kit, "Refresh assets", "refresh-cw", false, false)
                            .on_click(cx.listener(|this, _, _, cx| this.load_references(cx))),
                    ),
            )
            .when_some(self.error.as_ref(), |p, e| {
                p.child(div().text_color(kit.c("danger")).child(e.clone()))
            })
            .when(loading, |p| p.child("Loading…"))
            .when(!loading && self.error.is_none(), |p| p.child(body))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    if !this.query.is_empty() {
                        this.search.update(cx, |input, cx| input.set_text("", cx));
                        this.query.clear();
                        this.filter_references(cx);
                    }
                    cx.stop_propagation();
                }
            }))
    }
}

// A weak handle follows GPUI's drag lifetime, including Escape and canceled drags.
struct CurrentFile(WeakEntity<Drag>);
impl Global for CurrentFile {}

fn eligible(root: &Path, destination: &Path, entry: &AssetEntry, kind: &str) -> bool {
    !root.as_os_str().is_empty()
        && root == destination
        && !entry.protected
        && entry.kind != AssetKind::Folder
        && entry.kind == assets::kind_of(&entry.path)
        && accepts(kind, &entry.path)
}

fn still_file(root: &Path, path: &str) -> bool {
    let mut full = root.to_owned();
    for component in path.split('/') {
        full.push(component);
        if full.is_symlink() {
            return false;
        }
    }
    full.is_file()
}

impl Drag {
    pub(super) fn begin(&self, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let id = window.window_handle().window_id();
        let view = cx.new(|cx: &mut Context<Self>| {
            // The focused control may be in the form or the Game view.
            let escape = cx.intercept_keystrokes(move |event, window, cx| {
                if event.keystroke.key == "escape"
                    && window.window_handle().window_id() == id
                    && cx.stop_active_drag(window)
                {
                    cx.stop_propagation();
                }
            });
            cx.on_release(move |_, _| drop(escape)).detach();
            cx.observe_window_activation(window, |_, window, cx| {
                if !window.is_window_active() {
                    cx.stop_active_drag(window);
                }
            })
            .detach();
            self.clone()
        });
        cx.set_global(CurrentFile(view.downgrade()));
        view
    }

    pub(crate) fn current(cx: &App) -> Option<Entity<Drag>> {
        if !cx.has_active_drag() {
            return None;
        }
        cx.try_global::<CurrentFile>()?.0.upgrade()
    }

    pub(crate) fn matches(&self, destination: &Path, kind: &str, cx: &App) -> bool {
        self.source.upgrade().is_some_and(|source| {
            let view = source.read(cx);
            !view.busy()
                && view.draft.is_none()
                && view.entries.get(self.index) == Some(&self.entry)
                && eligible(view.thumbnails.root(), destination, &self.entry, kind)
        })
    }

    pub(crate) fn reference(&self, destination: &Path, kind: &str, cx: &App) -> Option<String> {
        (self.matches(destination, kind, cx) && still_file(destination, &self.entry.path))
            .then(|| self.entry.path.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{AssetKind, accepts, eligible, files, still_file};

    #[test]
    fn drops_require_same_project_live_regular_file_and_matching_schema_kind() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        std::fs::create_dir(root.join("assets")).unwrap();
        std::fs::write(root.join("assets/hero.png"), "hero").unwrap();
        let mut entry = files(root, "any").unwrap().remove(0);
        assert!(eligible(root, root, &entry, "image"));
        assert!(eligible(root, root, &entry, "any"));
        assert!(!eligible(root, root, &entry, "sound"));
        assert!(!eligible(root, &root.join("other"), &entry, "image"));
        assert!(!accepts("image", "test.image"));
        assert!(still_file(root, &entry.path));
        std::fs::remove_file(root.join(&entry.path)).unwrap();
        assert!(!still_file(root, &entry.path));
        std::fs::create_dir(root.join(&entry.path)).unwrap();
        assert!(!still_file(root, &entry.path));
        entry.protected = true;
        assert!(!eligible(root, root, &entry, "any"));
        entry.protected = false;
        entry.kind = AssetKind::Folder;
        assert!(!eligible(root, root, &entry, "any"));
        entry.kind = AssetKind::Image;
        entry.path = "../escape.png".to_owned();
        assert!(!eligible(root, root, &entry, "image"));
        #[cfg(unix)]
        {
            std::fs::write(root.join("local.png"), "test").unwrap();
            std::os::unix::fs::symlink(root, root.join("assets/link")).unwrap();
            assert!(!still_file(root, "assets/link/local.png"));
        }
    }
}
