use blockloom_app::mcp::{Host, Settings};
use blockloom_app::{AppHandle, Backend};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

#[path = "layout_bridge.rs"]
mod layout_bridge;

pub struct Bridge {
    child: Child,
    stdin: ChildStdin,
    replies: Receiver<String>,
    next_id: u64,
}

impl Bridge {
    fn spawn(data_dir: &std::path::Path) -> Bridge {
        let mut child = Command::new(env!("CARGO_BIN_EXE_blockloom-mcp"))
            .env("BLOCKLOOM_DATA_DIR", data_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn blockloom-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Bridge {
            child,
            stdin,
            replies: rx,
            next_id: 1,
        }
    }

    fn raw(&mut self, value: Value) {
        let text = serde_json::to_string(&value).unwrap();
        self.stdin.write_all(text.as_bytes()).unwrap();
        self.stdin.write_all(b"\n").unwrap();
        self.stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.raw(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let line = self
            .replies
            .recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|_| panic!("no reply to {method}"));
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["jsonrpc"], "2.0");
        assert_eq!(
            reply.get("id"),
            Some(&json!(id)),
            "reply id for {method}: {reply}"
        );
        reply
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.raw(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    fn result(&mut self, method: &str, params: Value) -> Value {
        let reply = self.request(method, params);
        assert!(reply.get("error").is_none(), "unexpected error: {reply}");
        reply["result"].clone()
    }

    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        self.result("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    fn ok(&mut self, tool: &str, arguments: Value) -> Value {
        let result = self.call(tool, arguments);
        assert_eq!(result["isError"], false, "{tool} failed: {result}");
        if let Some(structured) = result.get("structuredContent") {
            structured.clone()
        } else {
            let text = result["content"][0]["text"].as_str().unwrap_or_default();
            serde_json::from_str(text).unwrap_or_else(|_| json!({"text": text}))
        }
    }

    fn error(&mut self, tool: &str, arguments: Value) -> String {
        let result = self.call(tool, arguments);
        assert_eq!(
            result["isError"], true,
            "{tool} unexpectedly succeeded: {result}"
        );
        result["content"][0]["text"].as_str().unwrap().to_string()
    }

    fn close(mut self) {
        drop(self.stdin);
        let status = self.child.wait().expect("wait bridge");
        assert!(status.success(), "bridge exited with {status}");
    }
}

/// The end-to-end bridge scenario. `force_tcp` drives the token-guarded
/// loopback transport Windows uses, from any platform.
pub fn run(force_tcp: bool) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    unsafe {
        if force_tcp {
            std::env::set_var("BLOCKLOOM_MCP_TRANSPORT", "tcp");
        } else {
            std::env::remove_var("BLOCKLOOM_MCP_TRANSPORT");
        }
        std::env::set_var("BLOCKLOOM_DATA_DIR", &data);
        std::env::set_var("HOME", root.path());
        std::env::set_var("XDG_CONFIG_HOME", root.path().join("config"));
        std::env::set_var("BLOCKLOOM_MCP_BIN", env!("CARGO_BIN_EXE_blockloom-mcp"));
    }

    let backend = Backend::start(AppHandle::new(|_| {}));
    let mut host = Host::start(backend.clone());
    let studio_id = host.studio_id().to_string();
    let status = host.status();
    assert_eq!(status["enabled"], false);
    assert_eq!(status["access"], "edit");
    let socket = std::path::PathBuf::from(status["socket"].as_str().unwrap());
    assert!(
        !socket.exists(),
        "disabled MCP server must not leave a socket"
    );

    backend
        .dispatch(
            "create_project",
            json!({"name": "Demo", "mode": "TwoD", "sample": "platformer"}),
        )
        .unwrap();
    let status = host
        .request(&json!({"op": "set", "enabled": true, "access": "edit"}))
        .unwrap();
    assert_eq!(status["enabled"], true);
    assert!(socket.exists(), "enabled MCP server must listen");
    let tcp = force_tcp || cfg!(not(unix));
    assert_eq!(status["transport"], if tcp { "tcp" } else { "unix" });
    if tcp {
        assert_eq!(socket.extension().unwrap(), "port");
        check_tcp_auth(&socket);
    }
    assert!(Settings::load().enabled);
    assert_eq!(Settings::load().access, blockloom_app::mcp::Access::Edit);

    let mut bridge = Bridge::spawn(&data);
    let init = bridge.result(
        "initialize",
        json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "Test Client", "version": "1.0"}
        }),
    );
    assert_eq!(init["protocolVersion"], "2025-06-18");
    assert_eq!(init["serverInfo"]["name"], "blockloom");
    assert!(init["capabilities"]["tools"].is_object());
    assert!(
        init["instructions"]
            .as_str()
            .unwrap()
            .contains("list_studios")
    );
    bridge.notify("notifications/initialized", json!({}));

    let clients = host.status()["clients"].clone();
    assert_eq!(clients.as_array().unwrap().len(), 1, "clients: {clients}");
    assert_eq!(clients[0]["name"], "Test Client");
    assert_eq!(clients[0]["version"], "1.0");

    let listed = bridge.result("tools/list", json!({}));
    let tools = listed["tools"].as_array().unwrap();
    let names: BTreeSet<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    for required in [
        "list_studios",
        "get_studio_state",
        "search_game_tree",
        "inspect_actor",
        "read_blocks",
        "script_read",
        "script_grep",
        "multi_edit",
        "run_commands",
        "start_stop_play",
        "run_tests",
        "preview_input",
        "capture_screenshot",
        "get_play_state",
        "get_skill",
    ] {
        assert!(names.contains(required), "missing tool {required}");
    }
    assert!(!names.iter().any(|name| name.contains("publish")));
    assert!(!names.iter().any(|name| name.contains("delete_project")));
    assert_eq!(names.len(), 27);
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let required: Vec<&str> = tool["inputSchema"]["required"]
            .as_array()
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if name == "list_studios" {
            assert!(required.is_empty(), "list_studios takes no studio_id");
        } else {
            assert!(
                required.contains(&"studio_id"),
                "{name} schema must require studio_id"
            );
        }
        assert_eq!(tool["inputSchema"]["additionalProperties"], false, "{name}");
    }
    assert_eq!(bridge.request("ping", json!({})).get("error"), None);

    let studios = bridge.ok("list_studios", json!({}));
    let studios = studios["studios"].as_array().unwrap();
    assert_eq!(studios.len(), 1, "studios: {studios:?}");
    assert_eq!(studios[0]["studio_id"], studio_id.as_str());
    assert_eq!(studios[0]["name"], "Demo");
    assert_eq!(studios[0]["state"], "editing");

    let error = bridge.error("get_studio_state", json!({"studio_id": "bloom-missing"}));
    assert!(
        error.contains("No Blockloom editor has studio_id"),
        "{error}"
    );
    assert!(error.contains("list_studios"), "{error}");

    let state = bridge.ok("get_studio_state", json!({"studio_id": studio_id}));
    assert_eq!(state["project"]["name"], "Demo");
    assert_eq!(state["project"]["dimension"], "TwoD");
    assert_eq!(state["access"], "edit");
    let revision = state["project"]["revision"].as_u64().unwrap();

    let tree = bridge.ok("search_game_tree", json!({"studio_id": studio_id}));
    let actors = tree["actors"].as_array().unwrap();
    let player = actors
        .iter()
        .find(|actor| actor["name"] == "Player")
        .expect("platformer sample has Player");
    let player_id = player["actor_id"].as_str().unwrap().to_string();
    let scene_id = player["scene_id"].as_str().unwrap().to_string();
    let coin = actors
        .iter()
        .find(|actor| actor["name"] == "Coin")
        .expect("platformer sample has Coin");
    let coin_id = coin["actor_id"].as_str().unwrap().to_string();

    let filtered = bridge.ok(
        "search_game_tree",
        json!({"studio_id": studio_id, "query": "COIN"}),
    );
    assert!(filtered["actors"].as_array().unwrap().len() >= 5);
    let scene_only = bridge.ok(
        "search_game_tree",
        json!({"studio_id": studio_id, "scene_id": scene_id}),
    );
    assert_eq!(scene_only["total"], actors.len());

    let inspected = bridge.ok(
        "inspect_actor",
        json!({"studio_id": studio_id, "actor_id": player_id}),
    );
    assert_eq!(inspected["name"], "Player");
    assert!(inspected["components"].as_array().unwrap().len() >= 5);
    assert!(
        inspected["components"]
            .as_array()
            .unwrap()
            .iter()
            .any(|component| component["component"] == "CharacterMotor")
    );

    let blocks = bridge.ok(
        "read_blocks",
        json!({"studio_id": studio_id, "actor_id": coin_id}),
    );
    assert_eq!(blocks["name"], "Coin");
    assert!(!blocks["graph"]["strands"].as_array().unwrap().is_empty());
    assert!(
        !blocks["graph"]["strands"][0]["instructions"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let missing_actor = bridge.error(
        "inspect_actor",
        json!({"studio_id": studio_id, "actor_id": "nope"}),
    );
    assert!(
        missing_actor.contains("search_game_tree"),
        "{missing_actor}"
    );

    let vocabulary = bridge.ok("get_block_vocabulary", json!({"studio_id": studio_id}));
    assert!(vocabulary.is_object() && !vocabulary.as_object().unwrap().is_empty());
    let problems = bridge.ok("get_problems", json!({"studio_id": studio_id}));
    assert!(problems.is_array());
    let console = bridge.ok(
        "get_console_output",
        json!({"studio_id": studio_id, "limit": 5}),
    );
    assert!(console["total"].is_number());
    assert!(console["lines"].is_array());

    let skills = bridge.ok("list_skills", json!({"studio_id": studio_id}));
    assert!(
        skills
            .as_array()
            .unwrap()
            .iter()
            .any(|skill| skill["name"] == "blockloom-basics")
    );
    let basics = bridge.call(
        "get_skill",
        json!({"studio_id": studio_id, "name": "blockloom-basics"}),
    );
    assert_eq!(basics["isError"], false);
    assert!(
        basics["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Blockloom basics")
    );
    let bad_skill = bridge.error(
        "get_skill",
        json!({"studio_id": studio_id, "name": "unknown-skill"}),
    );
    assert!(bad_skill.contains("blockloom-basics"));

    let projects = bridge.ok("list_projects", json!({"studio_id": studio_id}));
    assert!(
        projects["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|project| project["name"] == "Demo")
    );

    // Multi-edit creates, reads and greps a script, then refuses stale and missing edits.
    let edit = bridge.ok(
        "multi_edit",
        json!({
            "studio_id": studio_id,
            "path": "assets/scripts/probe.rs",
            "create": true,
            "expected_revision": revision,
            "edits": [{"old_string": "", "new_string": "fn marker() -> &'static str { \"alpha\" }\n"}]
        }),
    );
    assert_eq!(edit["applied"], 1);
    let project_path = state["project"]["path"].as_str().unwrap();
    assert!(
        std::path::Path::new(project_path)
            .join("assets/scripts/probe.rs")
            .is_file()
    );

    let read = bridge.ok(
        "script_read",
        json!({"studio_id": studio_id, "path": "assets/scripts/probe.rs"}),
    );
    assert_eq!(read["text"], "fn marker() -> &'static str { \"alpha\" }\n");
    assert_eq!(read["total_lines"], 2);
    let ranged = bridge.ok(
        "script_read",
        json!({"studio_id": studio_id, "path": "assets/scripts/probe.rs", "start_line": 1, "end_line": 1}),
    );
    assert_eq!(ranged["text"], "fn marker() -> &'static str { \"alpha\" }");

    let found = bridge.ok(
        "script_search",
        json!({"studio_id": studio_id, "query": "probe"}),
    );
    assert_eq!(found["results"][0]["path"], "assets/scripts/probe.rs");
    let grep = bridge.ok(
        "script_grep",
        json!({"studio_id": studio_id, "pattern": "alpha"}),
    );
    assert_eq!(grep["matches"][0]["path"], "assets/scripts/probe.rs");
    assert_eq!(grep["matches"][0]["line"], 1);

    let replaced = bridge.ok(
        "multi_edit",
        json!({
            "studio_id": studio_id,
            "path": "assets/scripts/probe.rs",
            "edits": [{"old_string": "alpha", "new_string": "beta"}]
        }),
    );
    assert_eq!(replaced["applied"], 1);
    let read = bridge.ok(
        "script_read",
        json!({"studio_id": studio_id, "path": "assets/scripts/probe.rs"}),
    );
    assert!(read["text"].as_str().unwrap().contains("beta"));

    let mismatch = bridge.error(
        "multi_edit",
        json!({
            "studio_id": studio_id,
            "path": "assets/scripts/probe.rs",
            "edits": [{"old_string": "missing", "new_string": "x"}]
        }),
    );
    assert!(mismatch.contains("didn't match"), "{mismatch}");
    let read = bridge.ok(
        "script_read",
        json!({"studio_id": studio_id, "path": "assets/scripts/probe.rs"}),
    );
    assert!(read["text"].as_str().unwrap().contains("beta"));
    let stale = bridge.error(
        "multi_edit",
        json!({
            "studio_id": studio_id,
            "path": "assets/scripts/probe.rs",
            "expected_revision": revision + 99,
            "edits": [{"old_string": "beta", "new_string": "gamma"}]
        }),
    );
    assert!(stale.contains("call get_studio_state and retry"), "{stale}");

    // Authoring commands run, refuse non-authoring commands, and undo in one step.
    let added = bridge.ok(
        "run_commands",
        json!({
            "studio_id": studio_id,
            "expected_revision": revision,
            "commands": ["add-actor shape=Circle name=\"Probe Coin\""]
        }),
    );
    assert_eq!(added["applied"], 1);
    let tree = bridge.ok(
        "search_game_tree",
        json!({"studio_id": studio_id, "query": "Probe Coin"}),
    );
    assert_eq!(tree["total"], 1);
    let refused = bridge.error(
        "run_commands",
        json!({"studio_id": studio_id, "commands": ["close-project"]}),
    );
    assert!(refused.contains("isn't allowed"), "{refused}");
    let state_after = bridge.ok("get_studio_state", json!({"studio_id": studio_id}));
    assert_eq!(state_after["project"]["name"], "Demo");
    bridge.ok("undo", json!({"studio_id": studio_id}));
    let tree = bridge.ok(
        "search_game_tree",
        json!({"studio_id": studio_id, "query": "Probe Coin"}),
    );
    assert_eq!(tree["total"], 0);

    // A batch of commands is one undo step.
    let count = |bridge: &mut Bridge, query: &str| {
        bridge.ok(
            "search_game_tree",
            json!({"studio_id": studio_id, "query": query}),
        )["total"]
            .as_u64()
            .unwrap()
    };
    let batch = bridge.ok(
        "run_commands",
        json!({
            "studio_id": studio_id,
            "commands": [
                "add-actor shape=Circle name=\"Batch One\"",
                "add-actor shape=Circle name=\"Batch Two\"",
                "add-actor shape=Circle name=\"Batch Three\""
            ]
        }),
    );
    assert_eq!(batch["applied"], 3);
    assert_eq!(batch["undo_steps"], 1);
    assert_eq!(count(&mut bridge, "Batch"), 3);
    bridge.ok("undo", json!({"studio_id": studio_id}));
    assert_eq!(count(&mut bridge, "Batch"), 0);
    bridge.ok("redo", json!({"studio_id": studio_id}));
    assert_eq!(count(&mut bridge, "Batch"), 3);
    bridge.ok("undo", json!({"studio_id": studio_id}));
    assert_eq!(count(&mut bridge, "Batch"), 0);

    // A failing batch rolls back everything it did, unless atomic is false.
    let failing = [
        "add-actor shape=Circle name=\"Rolled Back\"",
        "rename-scene sceneId=no-such-scene name=Nowhere",
    ];
    let before = bridge.ok("get_studio_state", json!({"studio_id": studio_id}));
    let rolled = bridge.error(
        "run_commands",
        json!({"studio_id": studio_id, "commands": failing}),
    );
    assert!(rolled.contains("Command 2 of 2 failed"), "{rolled}");
    assert!(rolled.contains("rolled back"), "{rolled}");
    assert_eq!(count(&mut bridge, "Rolled Back"), 0);
    let after = bridge.ok("get_studio_state", json!({"studio_id": studio_id}));
    for key in ["can_undo", "can_redo"] {
        assert_eq!(after["project"][key], before["project"][key], "{key}");
    }
    assert_eq!(
        after["project"]["can_redo"], true,
        "the batch's redo survives"
    );
    let kept = bridge.error(
        "run_commands",
        json!({"studio_id": studio_id, "commands": failing, "atomic": false}),
    );
    assert!(kept.contains("one undo step"), "{kept}");
    assert_eq!(count(&mut bridge, "Rolled Back"), 1);
    bridge.ok("undo", json!({"studio_id": studio_id}));
    assert_eq!(count(&mut bridge, "Rolled Back"), 0);

    // Game systems: a new row comes with its starter file, and a set replaces
    // the whole list after checking it.
    let systems = bridge.ok(
        "run_commands",
        json!({
            "studio_id": studio_id,
            "commands": [
                "create-system id=waves",
                "set-systems {\"systems\":[{\"id\":\"waves\",\"path\":\"assets/scripts/systems/waves.rs\",\"enabled\":false}]}"
            ]
        }),
    );
    assert_eq!(systems["applied"], 2);
    let state_systems = bridge.ok("get_studio_state", json!({"studio_id": studio_id}));
    assert_eq!(
        state_systems["project"]["systems"],
        json!([{"id": "waves", "path": "assets/scripts/systems/waves.rs", "enabled": false}])
    );
    let starter = bridge.ok(
        "script_read",
        json!({"studio_id": studio_id, "path": "assets/scripts/systems/waves.rs"}),
    );
    assert!(starter["text"].as_str().unwrap().contains("export_system!"));
    let outside = bridge.error(
        "run_commands",
        json!({
            "studio_id": studio_id,
            "commands": ["set-systems {\"systems\":[{\"id\":\"x\",\"path\":\"../x.rs\"}]}"]
        }),
    );
    assert!(
        outside.contains("outside the project's scripts"),
        "{outside}"
    );

    // Read-only access refuses edits and playtest tools but keeps reads working.
    host.request(&json!({"op": "set", "access": "read"}))
        .unwrap();
    let denied = bridge.error(
        "run_commands",
        json!({"studio_id": studio_id, "commands": ["add-actor shape=Circle name=Blocked"]}),
    );
    assert!(denied.contains("Read-only"), "{denied}");
    assert!(denied.contains("Edit & playtest"), "{denied}");
    let denied_play = bridge.error(
        "start_stop_play",
        json!({"studio_id": studio_id, "action": "start"}),
    );
    assert!(denied_play.contains("Edit & playtest"), "{denied_play}");
    let state = bridge.ok("get_studio_state", json!({"studio_id": studio_id}));
    assert_eq!(state["access"], "read");
    host.request(&json!({"op": "set", "access": "edit"}))
        .unwrap();

    // Playtest tools fail with clear guidance when nothing is running.
    let not_running = bridge.error(
        "preview_input",
        json!({"studio_id": studio_id, "input": {"kind": "key", "code": "Space", "down": true}}),
    );
    assert!(not_running.contains("isn't running"), "{not_running}");
    let no_frame = bridge.error("capture_screenshot", json!({"studio_id": studio_id}));
    assert!(no_frame.contains("isn't running"), "{no_frame}");
    let no_state = bridge.error("get_play_state", json!({"studio_id": studio_id}));
    assert!(no_state.contains("isn't running"), "{no_state}");
    let not_paused = bridge.error("step_play", json!({"studio_id": studio_id}));
    assert!(not_paused.contains("isn't paused"), "{not_paused}");
    let bad_action = bridge.error(
        "start_stop_play",
        json!({"studio_id": studio_id, "action": "jump"}),
    );
    assert!(
        bad_action.contains("start, stop, pause or resume"),
        "{bad_action}"
    );

    // A second editor is addressed explicitly by studio_id.
    let backend_two = Backend::start(AppHandle::new(|_| {}));
    let mut host_two = Host::start(backend_two.clone());
    let studio_two = host_two.studio_id().to_string();
    assert_ne!(studio_id, studio_two);
    let studios = bridge.ok("list_studios", json!({}));
    let listed = studios["studios"].as_array().unwrap();
    assert_eq!(listed.len(), 2, "studios: {listed:?}");
    assert!(
        listed
            .iter()
            .any(|studio| studio["studio_id"] == studio_two.as_str())
    );
    let two_state = bridge.ok("get_studio_state", json!({"studio_id": studio_two}));
    assert!(two_state["project"].is_null());
    assert_eq!(two_state["studio_id"], studio_two.as_str());
    let one_state = bridge.ok("get_studio_state", json!({"studio_id": studio_id}));
    assert_eq!(one_state["project"]["name"], "Demo");
    layout_bridge::exercise(&backend_two, &mut host_two, &mut bridge, &studio_two);
    let one_state = bridge.ok("get_studio_state", json!({"studio_id": studio_id}));
    assert_eq!(one_state["project"]["name"], "Demo");
    host_two
        .request(&json!({"op": "set", "enabled": false}))
        .unwrap();
    let studios = bridge.ok("list_studios", json!({}));
    assert_eq!(studios["studios"].as_array().unwrap().len(), 1);
    drop(host_two);

    // Turning the server off closes the socket and stops tool calls.
    host.request(&json!({"op": "set", "enabled": false}))
        .unwrap();
    assert!(!socket.exists());
    let off = bridge.error("get_studio_state", json!({"studio_id": studio_id}));
    assert!(off.contains("No Blockloom editor has studio_id"), "{off}");
    let empty = bridge.ok("list_studios", json!({}));
    assert_eq!(empty["studios"].as_array().unwrap().len(), 0);
    assert!(!Settings::load().enabled);

    host.request(&json!({"op": "set", "enabled": true}))
        .unwrap();
    assert!(socket.exists());
    let studios = bridge.ok("list_studios", json!({}));
    assert_eq!(studios["studios"].as_array().unwrap().len(), 1);
    // The client was greeted again on the new connection.
    let clients = host.status()["clients"].clone();
    assert_eq!(clients.as_array().unwrap().len(), 1, "clients: {clients}");
    assert_eq!(clients[0]["name"], "Test Client");

    bridge.close();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !host.status()["clients"].as_array().unwrap().is_empty()
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(host.status()["clients"].as_array().unwrap().is_empty());

    host.request(&json!({"op": "set", "enabled": false}))
        .unwrap();
    drop(host);
    assert!(!socket.exists());
    backend
        .dispatch("close_project", json!({"discard": true}))
        .unwrap();
    backend.shutdown();
    backend_two.shutdown();
}

/// A loopback connection gets nothing without the port file's token.
fn check_tcp_auth(port_file: &std::path::Path) {
    use std::io::Read;
    let file: Value = serde_json::from_str(&std::fs::read_to_string(port_file).unwrap()).unwrap();
    let port = file["port"].as_u64().unwrap() as u16;
    let token = file["token"].as_str().unwrap().to_string();
    assert!(token.len() >= 32, "token too short: {token}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(port_file).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "port file must be private: {mode:o}");
    }
    // Skipping auth, a wrong token and an HTTP request each get one refusal
    // and a closed connection, never a tool reply.
    let info = json!({"op": "info"}).to_string();
    for first in [
        info.clone(),
        json!({"op": "auth", "token": "wrong"}).to_string(),
        "GET / HTTP/1.1".to_string(),
    ] {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream.write_all(format!("{first}\n").as_bytes()).unwrap();
        let mut out = String::new();
        stream
            .read_to_string(&mut out)
            .expect("the editor closes a refused connection");
        assert!(out.contains("token refused"), "{first}: {out}");
        assert!(!out.contains("studio_id"), "{first}: {out}");
        assert_eq!(out.lines().count(), 1, "{first}: {out}");
    }
    // The right token opens the usual protocol.
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let auth = json!({"op": "auth", "token": token}).to_string();
    stream
        .write_all(format!("{auth}\n{info}\n").as_bytes())
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["ok"], true);
    line.clear();
    reader.read_line(&mut line).unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(reply["ok"], true, "{reply}");
    assert!(reply["studio"]["studio_id"].is_string());
}
