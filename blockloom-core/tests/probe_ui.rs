use blockloom_core::ui_tree::UiScreen;

#[test]
fn probe_hud_bindings() {
    let text = match std::env::var_os("BLOCKLOOM_TEST_HUD") {
        Some(path) => std::fs::read_to_string(path).unwrap(),
        None => {
            let nodes = ["health", "coins", "score", "timer", "level", "lives"].map(|name| {
                serde_json::json!({
                    "name": name,
                    "widget": {"kind": "Label"},
                    "bindings": [{"property": "Text", "source": {"Variable": {"name": name}}}]
                })
            });
            serde_json::json!({"version": 2, "nodes": nodes}).to_string()
        }
    };
    let screen: UiScreen = serde_json::from_str(&text).unwrap();
    let doc = screen.lower().unwrap();
    for w in &doc.widgets {
        if !w.bindings.is_empty() {
            println!(
                "{} {:?} {:?}",
                w.element.id, w.bindings[0].property, w.bindings[0].source
            );
        }
    }
    let n = doc
        .widgets
        .iter()
        .filter(|w| !w.bindings.is_empty())
        .count();
    assert!(n > 5, "bindings {}", n);
}
