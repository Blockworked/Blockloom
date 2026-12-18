use blockloom_app::keymap;
use gpui::Keystroke;
use std::collections::HashMap;

#[derive(Clone)]
pub struct Shortcuts {
    lookup: HashMap<String, &'static str>,
    keys: HashMap<&'static str, Vec<String>>,
}

impl Shortcuts {
    pub fn keys(&self, id: &str) -> &[String] {
        self.keys.get(id).map(Vec::as_slice).unwrap_or_default()
    }
}

pub fn bindings(overrides: &keymap::Overrides) -> Shortcuts {
    let mut lookup = HashMap::new();
    let mut keys = HashMap::new();
    let actions = keymap::effective(overrides);
    for action in super::commands::ACTIONS {
        let Some((_, assigned)) = actions.iter().find(|(id, _)| id == action.id) else {
            continue;
        };
        for key in assigned {
            lookup.insert(key.to_ascii_lowercase(), action.id);
        }
        keys.insert(action.id, assigned.clone());
    }
    Shortcuts { lookup, keys }
}

pub fn chord(stroke: &Keystroke) -> String {
    let m = stroke.modifiers;
    let (ctrl, meta) = if cfg!(target_os = "macos") {
        (m.platform, m.control)
    } else {
        (m.control, m.platform)
    };
    let mut key = String::new();
    for (held, prefix) in [
        (meta, "Meta+"),
        (ctrl, "Ctrl+"),
        (m.alt, "Alt+"),
        (m.shift, "Shift+"),
    ] {
        if held {
            key.push_str(prefix);
        }
    }
    let mut chars = stroke.key.chars();
    if let Some(first) = chars.next() {
        key.extend(first.to_uppercase());
        key.push_str(chars.as_str());
    }
    key
}

pub fn action(keys: &Shortcuts, stroke: &Keystroke) -> Option<&'static str> {
    keys.lookup
        .get(&chord(stroke).to_ascii_lowercase())
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_use_default_and_custom_bindings_in_the_same_order() {
        let map = bindings(&keymap::Overrides::from([
            ("editor.pause".into(), vec!["F9".into()]),
            ("editor.profiler".into(), vec!["Ctrl+U".into()]),
        ]));
        assert_eq!(map.keys("editor.palette"), ["Ctrl+Shift+P", "Ctrl+K"]);
        assert_eq!(map.keys("editor.projectSettings"), ["Ctrl+,"]);
        assert_eq!(map.lookup.get("ctrl+u"), Some(&"editor.profiler"));
        assert_eq!(
            action(&map, &Keystroke::parse("f9").unwrap()),
            Some("editor.pause")
        );
        assert!(!map.lookup.contains_key("ctrl+alt+p"));
    }

    #[test]
    fn saved_overrides_replace_defaults_and_an_empty_binding_disables_it() {
        let map = bindings(&keymap::Overrides::from([
            ("undo".into(), vec!["Ctrl+U".into()]),
            ("redo".into(), vec![]),
        ]));
        assert_eq!(map.lookup.get("ctrl+`"), Some(&"editor.runLog"));
        assert_eq!(map.lookup.get("ctrl+b"), Some(&"editor.build"));
        assert_eq!(map.lookup.get("ctrl+f5"), Some(&"run_tests"));
        for (key, view) in [
            ("ctrl+1", "editor.showCode"),
            ("ctrl+2", "editor.showGame"),
            ("ctrl+3", "editor.showInterface"),
            ("ctrl+4", "editor.showDevices"),
            ("ctrl+\\", "editor.split"),
        ] {
            assert_eq!(map.lookup.get(key), Some(&view));
        }
        assert_eq!(map.lookup.get("ctrl+u"), Some(&"undo"));
        assert!(!map.lookup.contains_key("ctrl+z") && !map.lookup.contains_key("ctrl+y"));
        assert_eq!(
            action(&map, &Keystroke::parse("shift-f5").unwrap()),
            Some("stop_project")
        );
    }
}
