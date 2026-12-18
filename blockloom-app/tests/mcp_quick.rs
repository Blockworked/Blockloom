use blockloom_app::mcp::{config_snippet, quick_apply, quick_status};
use serde_json::Value;

#[test]
fn quick_connect_merges_preserves_and_removes_only_blockloom() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let config = root.path().join("config");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&config).unwrap();
    let bridge = root.path().join("bin").join("blockloom-mcp");
    std::fs::create_dir_all(bridge.parent().unwrap()).unwrap();
    std::fs::write(&bridge, "fake bridge").unwrap();

    // Cursor: a JSON config with another server and unrelated keys survives.
    let cursor = home.join(".cursor/mcp.json");
    std::fs::create_dir_all(cursor.parent().unwrap()).unwrap();
    std::fs::write(
        &cursor,
        r#"{"mcpServers":{"other":{"command":"other-mcp","args":[]}},"theme":"dark"}"#,
    )
    .unwrap();
    quick_apply("cursor", true, &home, &config, &bridge, Some("/tmp/bloom")).unwrap();
    let value: Value = serde_json::from_str(&std::fs::read_to_string(&cursor).unwrap()).unwrap();
    assert_eq!(value["theme"], "dark");
    assert_eq!(value["mcpServers"]["other"]["command"], "other-mcp");
    assert_eq!(
        value["mcpServers"]["blockloom"]["command"],
        bridge.to_string_lossy().as_ref()
    );
    assert_eq!(
        value["mcpServers"]["blockloom"]["args"],
        serde_json::json!([])
    );
    assert_eq!(
        value["mcpServers"]["blockloom"]["env"]["BLOCKLOOM_DATA_DIR"],
        "/tmp/bloom"
    );
    let status = quick_status(&home, &config, &bridge, Some("/tmp/bloom"));
    let row = status
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "cursor")
        .unwrap();
    assert_eq!(row["detected"], true);
    assert_eq!(row["configured"], true);

    // Reconnecting is idempotent; removing keeps the other server and keys.
    quick_apply("cursor", true, &home, &config, &bridge, Some("/tmp/bloom")).unwrap();
    quick_apply("cursor", false, &home, &config, &bridge, Some("/tmp/bloom")).unwrap();
    let value: Value = serde_json::from_str(&std::fs::read_to_string(&cursor).unwrap()).unwrap();
    assert_eq!(value["theme"], "dark");
    assert_eq!(value["mcpServers"]["other"]["command"], "other-mcp");
    assert!(value["mcpServers"].get("blockloom").is_none());
    let status = quick_status(&home, &config, &bridge, Some("/tmp/bloom"));
    let row = status
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "cursor")
        .unwrap();
    assert_eq!(row["configured"], false);

    // Invalid JSON is refused untouched instead of being overwritten.
    let vscode = config.join("Code/User/mcp.json");
    std::fs::create_dir_all(vscode.parent().unwrap()).unwrap();
    std::fs::write(&vscode, "{not json").unwrap();
    let error = quick_apply("vscode", true, &home, &config, &bridge, None).unwrap_err();
    assert!(error.contains("isn't valid JSON"), "{error}");
    assert_eq!(std::fs::read_to_string(&vscode).unwrap(), "{not json");
    quick_apply("vscode", false, &home, &config, &bridge, None).unwrap_err();
    assert_eq!(std::fs::read_to_string(&vscode).unwrap(), "{not json");

    // VS Code uses the servers key and stdio type.
    std::fs::write(&vscode, "{}").unwrap();
    quick_apply("vscode", true, &home, &config, &bridge, None).unwrap();
    let value: Value = serde_json::from_str(&std::fs::read_to_string(&vscode).unwrap()).unwrap();
    assert_eq!(value["servers"]["blockloom"]["type"], "stdio");
    assert_eq!(value["servers"]["blockloom"]["args"], serde_json::json!([]));

    // Codex CLI: a TOML section merges with existing text and removes cleanly.
    let codex = home.join(".codex/config.toml");
    std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
    std::fs::write(
        &codex,
        "model = \"o3\"\n\n[mcp_servers.other]\ncommand = \"other\"\n",
    )
    .unwrap();
    quick_apply("codex", true, &home, &config, &bridge, Some("/tmp/bloom")).unwrap();
    let text = std::fs::read_to_string(&codex).unwrap();
    assert!(text.contains("model = \"o3\""));
    assert!(text.contains("[mcp_servers.other]"));
    assert!(text.contains("[mcp_servers.blockloom]"));
    assert!(text.contains("env = { BLOCKLOOM_DATA_DIR = \"/tmp/bloom\" }"));
    let status = quick_status(&home, &config, &bridge, Some("/tmp/bloom"));
    let row = status
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "codex")
        .unwrap();
    assert_eq!(row["configured"], true);
    assert_eq!(row["detected"], true);

    // A moved bridge path replaces the stale section instead of duplicating it.
    let moved = root.path().join("moved").join("blockloom-mcp");
    std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
    std::fs::write(&moved, "fake bridge").unwrap();
    quick_apply("codex", true, &home, &config, &moved, None).unwrap();
    let text = std::fs::read_to_string(&codex).unwrap();
    assert_eq!(text.matches("[mcp_servers.blockloom]").count(), 1);
    assert!(text.contains(&moved.to_string_lossy().to_string()));
    assert!(!text.contains("BLOCKLOOM_DATA_DIR"));
    quick_apply("codex", false, &home, &config, &moved, None).unwrap();
    let text = std::fs::read_to_string(&codex).unwrap();
    assert!(text.contains("model = \"o3\""));
    assert!(text.contains("[mcp_servers.other]"));
    assert!(!text.contains("blockloom"));

    // Connecting without the built bridge names the fix and writes nothing.
    let missing = root.path().join("absent/blockloom-mcp");
    let claude = home.join(".claude.json");
    std::fs::write(&claude, "{}").unwrap();
    let error = quick_apply("claude-code", true, &home, &config, &missing, None).unwrap_err();
    assert!(error.contains("blockloom-mcp isn't installed"), "{error}");
    assert_eq!(std::fs::read_to_string(&claude).unwrap(), "{}");

    let snippet = config_snippet(&bridge, None);
    assert_eq!(
        snippet["mcpServers"]["blockloom"]["command"],
        bridge.to_string_lossy().as_ref()
    );
    assert_eq!(
        snippet["mcpServers"]["blockloom"]["args"],
        serde_json::json!([])
    );
}
