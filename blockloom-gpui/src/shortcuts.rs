use blockloom_app::keymap;
use gpui::Keystroke;
use std::collections::HashMap;

pub type Shortcuts = HashMap<String, &'static str>;

pub fn bindings(overrides: &keymap::Overrides) -> Shortcuts {
    let mut result = HashMap::new();
    for binding in keymap::KEYMAP {
        if !matches!(
            binding.action,
            "save_project"
                | "undo"
                | "redo"
                | "close_project"
                | "run_project"
                | "run_tests"
                | "editor.runLog"
                | "editor.build"
                | "stop_project"
                | "step_project"
                | "editor.showCode"
                | "editor.showGame"
                | "editor.showInterface"
                | "editor.showDevices"
                | "editor.split"
        ) {
            continue;
        }
        if let Some(keys) = overrides.get(binding.action) {
            for key in keys {
                result.insert(key.to_ascii_lowercase(), binding.action);
            }
        } else {
            for key in binding.keys {
                result.insert(key.to_ascii_lowercase(), binding.action);
            }
        }
    }
    result
}

pub fn action(keys: &Shortcuts, stroke: &Keystroke) -> Option<&'static str> {
    let m = stroke.modifiers;
    let (ctrl, meta) = if cfg!(target_os = "macos") {
        (m.platform, m.control)
    } else {
        (m.control, m.platform)
    };
    let mut key = String::new();
    for (held, prefix) in [
        (meta, "meta+"),
        (ctrl, "ctrl+"),
        (m.alt, "alt+"),
        (m.shift, "shift+"),
    ] {
        if held {
            key.push_str(prefix);
        }
    }
    key.push_str(&stroke.key.to_ascii_lowercase());
    keys.get(&key).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_overrides_replace_defaults_and_an_empty_binding_disables_it() {
        let map = bindings(&keymap::Overrides::from([
            ("undo".into(), vec!["Ctrl+U".into()]),
            ("redo".into(), vec![]),
        ]));
        assert_eq!(map.get("ctrl+`"), Some(&"editor.runLog"));
        assert_eq!(map.get("ctrl+b"), Some(&"editor.build"));
        assert_eq!(map.get("ctrl+f5"), Some(&"run_tests"));
        for (key, view) in [
            ("ctrl+1", "editor.showCode"),
            ("ctrl+2", "editor.showGame"),
            ("ctrl+3", "editor.showInterface"),
            ("ctrl+4", "editor.showDevices"),
            ("ctrl+\\", "editor.split"),
        ] {
            assert_eq!(map.get(key), Some(&view));
        }
        assert_eq!(map.get("ctrl+u"), Some(&"undo"));
        assert!(!map.contains_key("ctrl+z") && !map.contains_key("ctrl+y"));
        assert_eq!(
            action(&map, &Keystroke::parse("shift-f5").unwrap()),
            Some("stop_project")
        );
    }
}
