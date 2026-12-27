//! Read project assets off the UI thread. Files and names are optional hints,
//! so editing still works while an import is running or a file is missing.
use super::inputs::Set;
use blockloom_core::{assets, resources::ResourceIndex, rig2d::Rig, ui_layers, ui_tree::UiNode};
use std::{collections::BTreeMap, path::Path};

#[derive(Default, PartialEq)]
pub(crate) struct Assets {
    pub sounds: Set,
    pub images: Set,
    pub elements: Set,
    pub slots: BTreeMap<String, Set>,
    pub ik: Set,
}

#[derive(Default, PartialEq, Clone)]
pub(crate) struct References {
    pub rig: String,
    pub screens: Set,
}

impl References {
    pub fn load(&self, dir: &Path) -> Assets {
        let mut assets = Assets::default();
        for path in ResourceIndex::load(dir).resources.into_keys() {
            if assets::is_audio_asset(&path)
                && assets::audio_file(dir, &path).ok().flatten().is_some()
            {
                assets.sounds.insert(path);
            } else if path.starts_with("assets/")
                && matches!(assets::kind_of(&path), assets::AssetKind::Image)
            {
                assets.images.insert(path);
            }
        }
        let Ok(root) = dir.canonicalize() else {
            return assets;
        };
        let read = |path: &str| -> Option<String> {
            // Never follow a reference outside the project or into a pipe.
            let file = assets::resolve(&root, path)?.canonicalize().ok()?;
            if !file.starts_with(&root) || !file.is_file() {
                return None;
            }
            std::fs::read_to_string(file).ok()
        };
        for path in &self.screens {
            if let Some(text) = read(path)
                && let Ok(screen) = ui_layers::parse(path, &text)
            {
                collect_names(&mut assets.elements, &screen.nodes);
            }
        }
        if !self.rig.is_empty()
            && let Some(text) = read(&self.rig)
            && let Ok(rig) = Rig::parse(&text, &assets::parent_of(&self.rig))
        {
            for slot in &rig.slots {
                let items = assets.slots.entry(slot.name.clone()).or_default();
                if !slot.attachment.is_empty() {
                    items.insert(slot.attachment.clone());
                }
            }
            for (index, attachment) in rig.skins.iter().flat_map(|s| &s.attachments) {
                if let Some(slot) = rig.slots.get(*index) {
                    assets
                        .slots
                        .entry(slot.name.clone())
                        .or_default()
                        .insert(attachment.name.clone());
                }
            }
            assets.ik.extend(rig.ik.into_iter().map(|c| c.name));
        }
        assets
    }
}

fn collect_names(names: &mut Set, nodes: &[UiNode]) {
    for node in nodes {
        if !node.name.is_empty() {
            names.insert(node.name.clone());
        }
        collect_names(names, &node.children);
    }
}
