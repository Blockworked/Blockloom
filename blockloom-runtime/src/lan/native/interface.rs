//! Replay public HUD writes on admission, never local form input or save state.
use blockloom_core::vm::Effect;
use std::collections::BTreeMap;

const MAX_WRITES: usize = 4096;
const MAX_BYTES: usize = 512 * 1024;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Show(String),
    Hide(String),
    HideAll,
    Delete(String),
    Property(String, &'static str),
    Screen(String),
    Theme,
    Pause,
}

#[derive(Default)]
pub(super) struct Interface {
    scene: String,
    entries: BTreeMap<Key, (u64, Vec<u8>)>,
    order: u64,
    bytes: usize,
    overflow: bool,
}

impl Interface {
    pub(super) fn scene(&mut self, scene: &str) {
        if self.scene != scene {
            *self = Self {
                scene: scene.into(),
                ..Default::default()
            };
        }
    }

    pub(super) fn remember(&mut self, effect: &Effect) {
        if self.overflow {
            return;
        }
        let key = match effect {
            Effect::ShowElement { element } => Key::Show(element.id.clone()),
            Effect::HideElement { all: true, .. } => Key::HideAll,
            Effect::HideElement { id, .. } => Key::Hide(id.clone()),
            Effect::DeleteElement { id } => {
                self.entries.retain(|k, (_, bytes)| {
                    if matches!(k, Key::Show(name) | Key::Hide(name) | Key::Property(name, _) if name == id) {
                        self.bytes -= bytes.len() + 1;
                        return false;
                    }
                    true
                });
                Key::Delete(id.clone())
            }
            Effect::SetScreenOpen { screen, .. } => Key::Screen(screen.clone()),
            Effect::SetUiProp { id, prop, .. } => Key::Property(id.clone(), prop.name()),
            Effect::SetUiTheme { .. } => Key::Theme,
            Effect::SetPaused { .. } => Key::Pause,
            _ => return,
        };
        let bytes = serde_json::to_vec(effect).expect("public interface effect serializes");
        self.bytes += bytes.len() + 1;
        self.order += 1;
        if let Some((_, old)) = self.entries.insert(key, (self.order, bytes)) {
            self.bytes -= old.len() + 1;
        }
        if self.bytes + 1 > MAX_BYTES || self.entries.len() > MAX_WRITES {
            self.entries.clear();
            self.overflow = true;
        }
    }

    pub(super) fn check(&self) -> Result<(), String> {
        if self.overflow {
            return Err("The multiplayer interface exceeds 4096 entries or 512 KiB: reuse element IDs or reduce text and image data".into());
        }
        Ok(())
    }

    pub(super) fn baseline(&self) -> Option<Vec<u8>> {
        if self.entries.is_empty() {
            return None;
        }
        let mut sorted: Vec<_> = self.entries.values().collect();
        sorted.sort_unstable_by_key(|(order, _)| *order);
        let mut bytes = Vec::with_capacity(self.bytes + 1);
        bytes.push(b'[');
        for (_, row) in sorted {
            if bytes.len() > 1 {
                bytes.push(b',');
            }
            bytes.extend_from_slice(row);
        }
        bytes.push(b']');
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blockloom_core::{ui::UiProp, value::Evaluated};

    #[test]
    fn only_the_last_public_write_per_property_crosses_a_join() {
        let mut ui = Interface::default();
        ui.scene("room");
        ui.remember(&Effect::SaveVariable {
            actor: "a".into(),
            name: "private".into(),
            clear: false,
        });
        ui.remember(&Effect::SetFocus {
            id: "password".into(),
        });
        assert!(ui.baseline().is_none());
        let set = |score| Effect::SetUiProp {
            id: "score".into(),
            prop: UiProp::Value,
            value: Evaluated::Number(score),
        };
        ui.remember(&set(0.0));
        ui.remember(&Effect::SetScreenOpen {
            screen: "HUD".into(),
            open: true,
        });
        for i in 1..=10000 {
            ui.remember(&set(f64::from(i)));
        }
        let result = ui.baseline().unwrap();
        assert_eq!(result.len(), ui.bytes + 1);
        let got: Vec<Effect> = serde_json::from_slice(&result).unwrap();
        assert!(matches!(
            got.as_slice(),
            [
                Effect::SetScreenOpen { open: true, .. },
                Effect::SetUiProp {
                    value: Evaluated::Number(10000.),
                    ..
                }
            ]
        ));
        ui.remember(&Effect::DeleteElement { id: "score".into() });
        assert_eq!(ui.entries.len(), 2);
        ui.remember(&Effect::SetScreenOpen {
            screen: "a".repeat(MAX_BYTES),
            open: true,
        });
        assert!(ui.check().is_err());
        ui.scene("next");
        assert!(ui.check().is_ok() && ui.baseline().is_none());
    }
}
